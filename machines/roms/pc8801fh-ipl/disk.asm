; Replacement firmware for the PC-80S31 floppy disk unit (the sub-system built into
; the PC-8801 series), written from the published description of its command set
; and handshake; no code from NEC's ROM.
;
; Hardware (machines/parts/pc80s31.toml):
;   0000h-1FFFh ROM, 4000h-7FFFh RAM
;   FAh/FBh  uPD765A status / data (polled, non-DMA), F8h read: terminal count,
;   F8h write: motors, FCh-FFh 8255 cross-wired to the host's 8255
;
; Memory use (as documented for the original): 4000h write buffer, 5000h read
; buffer (4KB each; longer transfers run on into the next area), 7F00h work area,
; stack below 8000h. 6000h-7EFFh is left for programs the host loads here.
;
; Handshake: port C upper nibble is ours, the lower nibble the host's.
;   bit 0/4 DAV data valid, bit 1/5 RFD ready for data, bit 2/6 DAC data accepted,
;   bit 3/7 ATN attention (the host raises it before a command byte, or to abort).
; Fast transfers move two bytes per handshake: the first is read when DAV rises,
; the second when it falls.
;
; "Track" in commands is cylinder * 2 + head on a drive set double-sided (17h),
; the cylinder on a single-sided one. Sectors are 256 bytes, 16 to a track.

FDC_MSR   equ 0FAh
FDC_DATA  equ 0FBh
FDC_TC    equ 0F8h      ; read: terminal count
MOTOR     equ 0F8h      ; write: bit n = drive n motor
PPI_A     equ 0FCh      ; from the host
PPI_B     equ 0FDh      ; to the host
PPI_C     equ 0FEh
PPI_CTL   equ 0FFh
MARGIN    equ 0F7h      ; command 0Ah writes here

H_DAV     equ 01h       ; the host's signals, as we read them
H_RFD     equ 02h
H_DAC     equ 04h
H_ATN     equ 08h

DAV_ON    equ 09h       ; 8255 bit set/reset words for our signals
DAV_OFF   equ 08h
RFD_ON    equ 0Bh
RFD_OFF   equ 0Ah
DAC_ON    equ 0Dh
DAC_OFF   equ 0Ch
ATN_OFF   equ 0Eh

SECTORS   equ 16        ; per track
CYLINDERS equ 40
RETRIES   equ 4

WBUF      equ 4000h
RBUF      equ 5000h
STACK     equ 8000h

; work area
WORK      equ 7F00h
V_STATUS  equ WORK+00h  ; result status: bit 0 error, bit 6 data in the read buffer, bit 7 done
V_NSEC    equ WORK+01h  ; sectors of the last read (what 03h/12h send)
V_SURF    equ WORK+02h  ; bit n: drive n double-sided
V_RAW     equ WORK+03h  ; read-after-write requested (kept, not checked)
V_CYL     equ WORK+04h  ; head position of drives 0, 1 (FFh unknown)
V_LAST    equ WORK+08h  ; last FDC command and its result: cmd, ST0-ST2, C, H, R, N
V_MODE    equ WORK+10h  ; disk mode of drives 0, 1 (1Fh)
V_BOUND   equ WORK+12h  ; boundary mode (21h)
V_FILL    equ WORK+13h  ; format filler
V_RETRY   equ WORK+14h
V_FDCCMD  equ WORK+15h  ; FDC read or write command for disk_rw
V_CMDHD   equ WORK+16h  ; head << 2 | drive
V_C       equ WORK+17h
V_H       equ WORK+18h
V_DRIVES  equ WORK+19h  ; what 07h sends: bit 4 + n set, drive n is there
P_N      equ WORK+20h  ; parameters of the current command
P_DRV     equ WORK+21h
P_TRK     equ WORK+22h
P_SEC     equ WORK+23h
P_DRV2    equ WORK+24h
P_TRK2    equ WORK+25h
P_SEC2    equ WORK+26h
WORK_LEN  equ 30h

; ------------------------------------------------------------------ reset

        org 0
        di
        ld sp,STACK
        jp start

        org 38h         ; programs run here may enable interrupts (mode 1)
        ei
        ret

        org 66h
        retn

start:  ld a,91h        ; A in, B out, C upper half out (all low), lower half in
        out (PPI_CTL),a
        xor a
        out (PPI_B),a
        ld hl,WORK
        ld de,WORK+1
        ld bc,WORK_LEN-1
        ld (hl),0
        ldir
        ld a,0FFh
        ld (V_CYL),a
        ld (V_CYL+1),a
        ld (V_FILL),a
        ld a,01h        ; 2D, 256-byte sectors
        ld (V_MODE),a
        ld (V_MODE+1),a
        ld a,80h
        ld (V_STATUS),a
        ld a,0Fh        ; no drives known before INITIALIZE
        ld (V_DRIVES),a
        call fdc_specify

; ------------------------------------------------------------------ command loop

main:   ld sp,STACK
        call get_cmd
dispatch:
        ld hl,main      ; every command returns to the loop
        push hl
        cp NCMDS
        ret nc          ; unknown command: ignored
        add a,a
        ld l,a
        ld h,0
        ld de,cmd_table
        add hl,de
        ld a,(hl)
        inc hl
        ld h,(hl)
        ld l,a
        jp (hl)

cmd_table:
        dw c_init, c_write, c_read, c_send, c_copy, c_format, c_result, c_drive
        dw c_test, c_sendmem, c_margin, c_sendmem2, c_recvmem, c_exec, c_load, c_save
        dw c_loadgo, c_fwrite, c_fsend, c_errinfo, c_sense, c_fsendmem, c_frecvmem, c_setsurf
        dw c_getsurf, c_rawon, c_rawoff, c_resume, c_setbrk, c_setreg, c_getreg, c_setmode
        dw c_getmode, c_setbound, c_getbound, c_ready, c_xformat
NCMDS   equ ($ - cmd_table) / 2

; ------------------------------------------------------------------ handshake

; Wait for ATN, then receive the command byte into A.
get_cmd:
        call signals_off
.atn:   in a,(PPI_C)
        and H_ATN
        jr z,.atn
cmd_after_atn:
        ld a,RFD_ON
        out (PPI_CTL),a
.dav:   in a,(PPI_C)
        and H_DAV
        jr z,.dav
        ld a,RFD_OFF
        out (PPI_CTL),a
        in a,(PPI_A)
        push af
        ld a,DAC_ON
        out (PPI_CTL),a
.ndav:  in a,(PPI_C)
        and H_DAV
        jr nz,.ndav
        ld a,DAC_OFF
        out (PPI_CTL),a
        pop af
        ret

; The host raised ATN in the middle of a transfer: drop it and take the new command.
atn_abort:
        ld sp,STACK
        call signals_off
        call cmd_after_atn
        jp dispatch

signals_off:
        ld a,DAV_OFF
        out (PPI_CTL),a
        ld a,RFD_OFF
        out (PPI_CTL),a
        ld a,DAC_OFF
        out (PPI_CTL),a
        ret

; Receive a byte into A (BC, DE, HL kept).
recv_byte:
        ld a,RFD_ON
        out (PPI_CTL),a
.dav:   in a,(PPI_C)
        bit 3,a
        jp nz,atn_abort
        rra
        jr nc,.dav
        ld a,RFD_OFF
        out (PPI_CTL),a
        in a,(PPI_A)
        push af
        ld a,DAC_ON
        out (PPI_CTL),a
.ndav:  in a,(PPI_C)
        rra
        jr c,.ndav
        ld a,DAC_OFF
        out (PPI_CTL),a
        pop af
        ret

; Send A (BC, DE, HL kept).
send_byte:
        push af
.rfd:   in a,(PPI_C)
        bit 3,a
        jp nz,atn_abort
        and H_RFD
        jr z,.rfd
        pop af
        out (PPI_B),a
        ld a,DAV_ON
        out (PPI_CTL),a
.dac:   in a,(PPI_C)
        bit 3,a
        jp nz,atn_abort
        and H_DAC
        jr z,.dac
        ld a,DAV_OFF
        out (PPI_CTL),a
.ndac:  in a,(PPI_C)
        and H_DAC
        jr nz,.ndac
        ret

; Send BC bytes from HL.
send_block:
        ld a,b
        or c
        ret z
        ld a,(hl)
        call send_byte
        inc hl
        dec bc
        jr send_block

; Receive BC bytes to HL.
recv_block:
        ld a,b
        or c
        ret z
        call recv_byte
        ld (hl),a
        inc hl
        dec bc
        jr recv_block

; Send BC bytes from HL, two per handshake.
fsend_block:
        ld a,b
        or c
        ret z
.rfd:   in a,(PPI_C)
        bit 3,a
        jp nz,atn_abort
        and H_RFD
        jr z,.rfd
        ld a,(hl)
        inc hl
        out (PPI_B),a
        ld a,DAV_ON
        out (PPI_CTL),a
.dac:   in a,(PPI_C)
        bit 3,a
        jp nz,atn_abort
        and H_DAC
        jr z,.dac
        ld a,(hl)
        inc hl
        out (PPI_B),a
        ld a,DAV_OFF
        out (PPI_CTL),a
.ndac:  in a,(PPI_C)
        and H_DAC
        jr nz,.ndac
        dec bc
        dec bc
        jr fsend_block

; Receive BC bytes to HL, two per handshake.
frecv_block:
        ld a,b
        or c
        ret z
        ld a,RFD_ON
        out (PPI_CTL),a
.dav:   in a,(PPI_C)
        bit 3,a
        jp nz,atn_abort
        rra
        jr nc,.dav
        ld a,RFD_OFF
        out (PPI_CTL),a
        in a,(PPI_A)
        ld (hl),a
        inc hl
        ld a,DAC_ON
        out (PPI_CTL),a
.ndav:  in a,(PPI_C)
        rra
        jr c,.ndav
        in a,(PPI_A)
        ld (hl),a
        inc hl
        ld a,DAC_OFF
        out (PPI_CTL),a
        dec bc
        dec bc
        jr frecv_block

; Parameters: sectors, drive, track, sector.
get_rw:
        call recv_byte
        ld (P_N),a
get_dts:
        call recv_byte
        and 1
        ld (P_DRV),a
        call recv_byte
        ld (P_TRK),a
        call recv_byte
        ld (P_SEC),a
        ret

; A 16-bit parameter, high byte first, into HL.
get_word:
        call recv_byte
        ld h,a
        call recv_byte
        ld l,a
        ret

; Start address and count into HL and BC.
get_addr_count:
        call get_word
        push hl
        call get_word
        ld b,h
        ld c,l
        pop hl
        ret

; P_N sectors in bytes, into BC.
nsec_bytes:
        ld a,(P_N)
        ld b,a
        ld c,0
        ret

set_status:     ; Z: 80h (done), NZ: 81h (done, error)
        ld a,80h
        jr z,.s
        inc a
.s:     ld (V_STATUS),a
        ret

; ------------------------------------------------------------------ commands

c_init:                         ; 00h
        ld a,03h
        out (MOTOR),a
        call fdc_specify
        ; a drive is there when its head finds track 0 (a normal end, ST0 =
        ; 20h + drive), with or without a disk in it
        ld e,0Fh
        xor a
        call recalibrate
        ld a,b
        cp 20h
        jr nz,.d1
        set 4,e
.d1:    ld a,1
        call recalibrate
        ld a,b
        cp 21h
        jr nz,.d2
        set 5,e
.d2:    ld a,e
        ld (V_DRIVES),a
        ld a,80h
        ld (V_STATUS),a
        ret

c_write:                        ; 01h: sectors, drive, track, sector, data
        call get_rw
        call nsec_bytes
        ld hl,WBUF
        call recv_block
write_wbuf:
        ld hl,WBUF
write_hl:
        ld a,45h                ; WRITE DATA, MFM
        call disk_rw
        jr set_status

c_read:                         ; 02h: sectors, drive, track, sector
        call get_rw
        ld a,(P_N)
        ld (V_NSEC),a
        ld hl,RBUF
        call read_hl
        ret nz
        ld a,0C0h               ; done, data in the buffer
        ld (V_STATUS),a
        ret

read_hl:
        ld a,46h                ; READ DATA, MFM
        call disk_rw
        jr set_status

c_send:                         ; 03h
        ld a,(V_NSEC)
        ld b,a
        ld c,0
        ld hl,RBUF
        call send_block
sent:   ld hl,V_STATUS
        res 6,(hl)
        ret

c_copy:                         ; 04h: sectors, drive, track, sector (from), drive, track, sector (to)
        call get_rw
        ld a,(P_DRV)
        ld d,a
        ld a,(P_TRK)
        ld e,a
        ld a,(P_SEC)
        push af
        push de
        call get_dts
        ld a,(P_DRV)
        ld (P_DRV2),a
        ld a,(P_TRK)
        ld (P_TRK2),a
        ld a,(P_SEC)
        ld (P_SEC2),a
        pop de
        pop af
        ld (P_SEC),a
        ld a,e
        ld (P_TRK),a
        ld a,d
        ld (P_DRV),a
        ld a,(P_N)
        or a
        jp z,set_status
        ld b,a
.sec:   push bc
        ld a,1
        ld (P_N),a
        ld hl,WBUF
        call read_hl            ; one sector from the source (moves P_TRK/P_SEC on)
        jr nz,.err
        call swap_pos
        ld hl,WBUF
        call write_hl           ; ... to the destination
        push af
        call swap_pos
        pop af
        jr nz,.err
        pop bc
        djnz .sec
        xor a
        jp set_status
.err:   pop bc
        ret                     ; status already says error

swap_pos:                       ; exchange P_DRV/P_TRK/P_SEC with P_DRV2/P_TRK2/P_SEC2
        ld hl,P_DRV
        ld de,P_DRV2
        ld b,3
.l:     ld a,(de)
        ld c,(hl)
        ld (hl),a
        ld a,c
        ld (de),a
        inc hl
        inc de
        djnz .l
        ret

c_format:                       ; 05h: drive
        ld a,0FFh
        ld (V_FILL),a
        call recv_byte
        jp format_disk

c_result:                       ; 06h
        ld a,(V_STATUS)
        jp send_byte

c_drive:                        ; 07h: bit 4 + n: drive n is there (as INITIALIZE
        ld a,(V_DRIVES)         ; found it; N88-BASIC counts these bits). Not
        jp send_byte            ; whether a disk is in: that is 23h

c_test:                         ; 08h: memory test result (always good)
        ld a,80h
        jp send_byte

c_sendmem:                      ; 09h: start, end
        call get_word
        push hl
        call get_word
        pop de
        or a
        sbc hl,de
        inc hl
        ld b,h
        ld c,l
        ex de,hl
        jp send_block

c_margin:                       ; 0Ah: data
        call recv_byte
        out (MARGIN),a
        ret

c_sendmem2:                     ; 0Bh: start, count
        call get_addr_count
        jp send_block

c_recvmem:                      ; 0Ch: start, count
        call get_addr_count
        jp recv_block

c_exec:                         ; 0Dh: address (a RET comes back to the loop)
        call get_word
        jp (hl)

c_load:                         ; 0Eh: sectors, drive, track, sector, address
        call get_rw
        call get_word
        jp read_hl

c_save:                         ; 0Fh: sectors, drive, track, sector, address
        call get_rw
        call get_word
        jp write_hl

c_loadgo:                       ; 10h: drive 1, track 0, sector 1 to 5000h, run it
        call c_init
        ld a,1
        ld (P_N),a
        ld (P_SEC),a
        xor a
        ld (P_DRV),a
        ld (P_TRK),a
        ld hl,5000h
        call read_hl
        ret nz
        jp 5000h

c_fwrite:                       ; 11h: as 01h, the data two bytes per handshake
        call get_rw
        call nsec_bytes
        ld hl,WBUF
        call frecv_block
        jp write_wbuf

c_fsend:                        ; 12h: as 03h, two bytes per handshake
        ld a,(V_NSEC)
        ld b,a
        ld c,0
        ld hl,RBUF
        call fsend_block
        jp sent

c_errinfo:                      ; 13h: last FDC command and result (8 bytes)
        ld hl,V_LAST
        ld bc,8
        jp send_block

c_sense:                        ; 14h: drive -> ST3 (ready always set)
        call recv_byte
        call sense_drive
        or 20h
        jp send_byte

c_fsendmem:                     ; 15h: start, count
        call get_addr_count
        jp fsend_block

c_frecvmem:                     ; 16h: start, count
        call get_addr_count
        jp frecv_block

c_setsurf:                      ; 17h: bit n set: drive n double-sided
        call recv_byte
        ld (V_SURF),a
        ret

c_getsurf:                      ; 18h
        ld a,(V_SURF)
        jp send_byte

c_rawon:                        ; 19h
        ld a,1
        ld (V_RAW),a
        ret

c_rawoff:                       ; 1Ah
        xor a
        ld (V_RAW),a
        ret

c_resume:                       ; 1Bh: no debugger here
        ret

c_setbrk:                       ; 1Ch: address (ignored)
        jp get_word

c_setreg:                       ; 1Dh: register, value (ignored)
        call recv_byte
        jp get_word

c_getreg:                       ; 1Eh: register -> 0000h
        call recv_byte
        xor a
        call send_byte
        xor a
        jp send_byte

c_setmode:                      ; 1Fh: drive, disk code
        call recv_byte
        call mode_ptr
        call recv_byte
        ld (hl),a
        ret

c_getmode:                      ; 20h: drive -> disk code
        call recv_byte
        call mode_ptr
        ld a,(hl)
        jp send_byte

mode_ptr:
        and 1
        ld hl,V_MODE
        add a,l
        ld l,a
        ret

c_setbound:                     ; 21h
        call recv_byte
        ld (V_BOUND),a
        ret

c_getbound:                     ; 22h
        ld a,(V_BOUND)
        jp send_byte

c_ready:                        ; 23h: drive -> 00h a disk is in, FFh none
        call recv_byte
        call drive_ready
        ld a,0
        jr nz,.s
        dec a
.s:     jp send_byte

c_xformat:                      ; 24h: drive, filler
        call recv_byte
        push af
        call recv_byte
        ld (V_FILL),a
        pop af
        jp format_disk

; ------------------------------------------------------------------ disk

; Move P_N sectors between the disk (P_DRV, P_TRK, P_SEC on) and HL. A: the
; FDC command (46h read, 45h write). Z when all went well; P_TRK/P_SEC end up
; past the last sector.
disk_rw:
        ld (V_FDCCMD),a
        ld a,(P_N)
        or a
        ret z
        ld b,a
.sec:   push bc
        push hl
        call sector_io
        pop hl
        pop bc
        ret nz
        inc h
        ld a,(P_SEC)
        inc a
        cp SECTORS+1
        jr c,.same
        ld a,(P_TRK)
        inc a
        ld (P_TRK),a
        ld a,1
.same:  ld (P_SEC),a
        djnz .sec
        xor a
        ret

; One sector, with retries.
sector_io:
        ld a,RETRIES
        ld (V_RETRY),a
.try:   push hl
        call locate
        pop hl
        push hl
        call fdc_xfer
        pop hl
        ret z
        ld a,(V_LAST+1)         ; drive not ready: no use trying again
        and 08h
        jr nz,.fail
        ld a,(P_DRV)
        call recalibrate
        ld a,(V_RETRY)
        dec a
        ld (V_RETRY),a
        jr nz,.try
.fail:  or 1
        ret

; Work out cylinder and head for P_DRV/P_TRK and seek there.
locate:
        ld a,(P_DRV)
        and 1
        ld c,a
        ld a,(V_SURF)
        bit 0,c
        jr z,.d0
        rrca
.d0:    and 1                   ; double-sided?
        ld a,(P_TRK)
        ld e,0
        jr z,.ss
        srl a
        rl e
.ss:    ld d,a
        ld (V_C),a
        ld a,e
        ld (V_H),a
        add a,a
        add a,a
        or c
        ld (V_CMDHD),a
seek:                           ; C: drive, D: cylinder
        ld hl,V_CYL
        ld b,0
        add hl,bc
        ld a,(hl)
        cp d
        ret z
        ld (hl),d
        ld a,0Fh                ; SEEK
        call fdc_out
        ld a,c
        call fdc_out
        ld a,d
        call fdc_out
        jr sense_int

; A: drive. Returns ST0 in B.
recalibrate:
        and 1
        ld c,a
        ld a,07h                ; RECALIBRATE
        call fdc_out
        ld a,c
        call fdc_out
        call sense_int
        ld hl,V_CYL
        ld a,l
        add a,c
        ld l,a                  ; (V_CYL is 7F04h: no carry)
        ld (hl),0
        ret

; Wait for the end of a seek. Returns ST0 in B.
sense_int:
        ld a,08h                ; SENSE INTERRUPT STATUS
        call fdc_out
        call fdc_in
        cp 80h                  ; nothing yet
        jr z,sense_int
        ld b,a
        call fdc_in             ; present cylinder
        bit 5,b                 ; a ready change rather than the seek end: ask again
        jr z,sense_int
        ret

; A: drive -> NZ when a disk is in
drive_ready:
        call sense_drive
        and 20h
        ret

; A: drive -> ST3
sense_drive:
        and 1
        push af
        ld a,04h                ; SENSE DRIVE STATUS
        call fdc_out
        pop af
        call fdc_out
        jp fdc_in

fdc_specify:
        ld a,03h                ; SPECIFY
        call fdc_out
        ld a,0DFh               ; step rate, head unload time
        call fdc_out
        ld a,03h                ; head load time, non-DMA
        jp fdc_out

; Read or write one 256-byte sector at V_C/V_H/P_SEC to/from HL.
fdc_xfer:
        ld a,(V_FDCCMD)
        ld (V_LAST),a
        call fdc_out
        ld a,(V_CMDHD)
        call fdc_out
        ld a,(V_C)
        call fdc_out
        ld a,(V_H)
        call fdc_out
        ld a,(P_SEC)
        call fdc_out
        ld a,1                  ; N: 256 bytes
        call fdc_out
        ld a,(P_SEC)            ; EOT: this sector only
        call fdc_out
        ld a,0Eh                ; GPL
        call fdc_out
        ld a,0FFh               ; DTL
        call fdc_out
        ld b,0                  ; 256 bytes
        ld a,(V_FDCCMD)
        cp 45h
        jr z,.wr
.rd:    in a,(FDC_MSR)
        rla                     ; RQM -> carry, execution bit -> bit 6
        jr nc,.rd
        and 40h
        jr z,fdc_result         ; stopped early: an error
        in a,(FDC_DATA)
        ld (hl),a
        inc hl
        djnz .rd
        in a,(FDC_TC)
        jr fdc_result
.wr:    in a,(FDC_MSR)
        rla
        jr nc,.wr
        and 40h
        jr z,fdc_result
        ld a,(hl)
        out (FDC_DATA),a
        inc hl
        djnz .wr
        in a,(FDC_TC)

; Read the 7 result bytes into V_LAST+1; Z when ST0 says the command ended normally.
fdc_result:
        ld hl,V_LAST+1
        ld b,7
.r:     call fdc_in
        ld (hl),a
        inc hl
        djnz .r
        ld a,(V_LAST+1)
        and 0C0h
        ret

; Format every track of drive A with V_FILL.
format_disk:
        and 1
        ld (P_DRV),a
        call recalibrate
        xor a
        ld (P_TRK),a
.trk:   call locate
        ld a,4Dh                ; FORMAT A TRACK, MFM
        ld (V_LAST),a
        call fdc_out
        ld a,(V_CMDHD)
        call fdc_out
        ld a,1                  ; N
        call fdc_out
        ld a,SECTORS
        call fdc_out
        ld a,32h                ; GPL
        call fdc_out
        ld a,(V_FILL)
        call fdc_out
        ld e,1
.id:    ld a,(V_C)
        call fmt_byte
        jr nz,.res
        ld a,(V_H)
        call fmt_byte
        jr nz,.res
        ld a,e
        call fmt_byte
        jr nz,.res
        ld a,1
        call fmt_byte
        jr nz,.res
        inc e
        ld a,e
        cp SECTORS+1
        jr c,.id
.res:   call fdc_result
        jp nz,set_status
        ld a,(P_TRK)
        inc a
        ld (P_TRK),a
        ld b,a
        ld a,(P_DRV)            ; double-sided: twice the tracks
        ld c,a
        ld a,(V_SURF)
        bit 0,c
        jr z,.d0
        rrca
.d0:    and 1
        ld a,CYLINDERS
        jr z,.n
        add a,a
.n:     cp b
        jr nz,.trk
        xor a
        jp set_status

; Hand A to the FDC during a format; NZ when the FDC has stopped taking data.
fmt_byte:
        ld d,a
.w:     in a,(FDC_MSR)
        rla
        jr nc,.w
        and 40h
        jr z,.stop
        ld a,d
        out (FDC_DATA),a
        xor a
        ret
.stop:  or 1
        ret

; A to the FDC data register, when it asks for a byte.
fdc_out:
        push af
.w:     in a,(FDC_MSR)
        and 0C0h
        cp 80h
        jr nz,.w
        pop af
        out (FDC_DATA),a
        ret

; A byte from the FDC data register, when it has one.
fdc_in:
        in a,(FDC_MSR)
        and 0C0h
        cp 0C0h
        jr nz,fdc_in
        in a,(FDC_DATA)
        ret

        assert $ <= 2000h, "the ROM is 8KB"
