; Replacement main ROM for a PC-8801FH that only boots disks: no BASIC, no BIOS.
; Written for this emulator; no code from NEC's ROM.
;
; At power-on it sets the hardware up the way a disk game finds it after the
; original ROM has booted it in V2 mode (80x20 text, analog palette with the 8
; standard colours, text DMA, main RAM in view), asks the disk unit for track 0
; sector 1 of drive 1, puts those 256 bytes at C000h and jumps there with
; interrupts off. Without a disk, or when it cannot be read, it says so (in the
; text font, when the machine has one) and tries again.
;
; The disk unit is driven through the 8255 at FCh-FFh with the documented
; handshake (see disk.asm).

PPI_A     equ 0FCh
PPI_B     equ 0FDh
PPI_C     equ 0FEh
PPI_CTL   equ 0FFh

U_DAV     equ 01h       ; the disk unit's signals, as we read them
U_RFD     equ 02h
U_DAC     equ 04h

DAV_ON    equ 09h       ; 8255 bit set/reset words for ours
DAV_OFF   equ 08h
RFD_ON    equ 0Bh
RFD_OFF   equ 0Ah
DAC_ON    equ 0Dh
DAC_OFF   equ 0Ch
ATN_ON    equ 0Fh
ATN_OFF   equ 0Eh

IPL       equ 0C000h
TEXT      equ 0F3C8h    ; text screen: 20 rows of 80 characters + 20 attribute pairs
ROW       equ 120
ROWS      equ 20
PLAIN     equ 00h       ; attribute: plain (the CRTC is set for black-and-white attributes)

        org 0
        di
        ld sp,IPL
        jp boot

        org 38h
        ei
        ret

        org 66h
        retn

boot:   xor a
        out (0E6h),a            ; interrupts masked
        ld a,0FFh
        out (71h),a             ; no extension ROM
        out (5Fh),a             ; main RAM at C000h-FFFFh
        ld a,0A9h               ; analog palette, high-speed text VRAM, ROM bank 1
        out (32h),a
        ld a,23h                ; 80 columns, monochrome text (bit 1)
        out (30h),a
        ld a,19h                ; 200 lines, colour graphics shown, N88 ROM
        out (31h),a
        ld a,0F0h               ; text and every graphics plane shown
        out (53h),a
        xor a
        out (52h),a             ; black border

        ; palette: colour n = B (bit 0), R (bit 1), G (bit 2), each 0 or 7
        ld c,54h
        ld b,0
.pal:   xor a
        bit 0,b
        jr z,.nb
        or 07h
.nb:    bit 1,b
        jr z,.nr
        or 38h
.nr:    out (c),a               ; blue and red
        ld a,40h
        bit 2,b
        jr z,.ng
        or 07h
.ng:    out (c),a               ; green
        inc c
        inc b
        bit 3,b
        jr z,.pal
        ld a,80h                ; background: black
        out (54h),a
        ld a,0C0h
        out (54h),a

        ; text screen: blank, plain
        ld hl,TEXT
        ld c,ROWS
.row:   ld b,80
.ch:    ld (hl),' '
        inc hl
        djnz .ch
        ld b,ROWS
.at:    ld (hl),80
        inc hl
        ld (hl),PLAIN
        inc hl
        djnz .at
        dec c
        jr nz,.row

        ; CRTC and DMA: 80x20, character height for the monitor in use
        xor a
        out (51h),a             ; reset, then 5 parameters
        ld a,0A0h
        out (68h),a             ; DMA off while it is set up
        ld a,low(TEXT)
        out (64h),a
        ld a,high(TEXT)
        out (64h),a
        ld a,low(ROWS*ROW-1)
        out (65h),a
        ld a,high(ROWS*ROW-1) | 80h     ; read transfer
        out (65h),a
        ld hl,crtc_24k
        in a,(40h)
        bit 1,a                 ; 15kHz monitor
        jr z,.p
        ld hl,crtc_15k
.p:     ld b,5
.pp:    ld a,(hl)
        out (50h),a
        inc hl
        djnz .pp
        ld a,43h
        out (51h),a             ; interrupt mask
        ld a,0E4h
        out (68h),a             ; channel 2 on, auto load
        ld a,20h
        out (51h),a             ; display on
        ld a,80h
        out (51h),a             ; cursor off
        xor a
        out (50h),a
        out (50h),a

        ld a,91h                ; A in, B out, C upper half out, lower half in
        out (PPI_CTL),a

        ; the disk unit: initialise, both drives double-sided
        xor a
        call put_cmd
        ld a,17h
        call put_cmd
        ld a,0Fh
        call put_data

wait_disk:
        ld a,23h                ; a disk in drive 1? (00h yes, FFh no)
        call put_cmd
        xor a
        call put_data
        call get_data
        or a
        jr z,read_ipl
        ld hl,msg_insert
        call show
        call pause
        jr wait_disk

read_ipl:
        ld hl,msg_boot
        call show
        ld a,02h                ; read: 1 sector, drive 1, track 0, sector 1
        call put_cmd
        ld a,1
        call put_data
        xor a
        call put_data
        xor a
        call put_data
        ld a,1
        call put_data
        ld a,06h                ; result status
        call put_cmd
        call get_data
        rra                     ; bit 0: error
        jr nc,.ok
        ld hl,msg_error
        call show
        call pause
        jr wait_disk
.ok:    ld a,03h                ; send data
        call put_cmd
        ld hl,IPL
        ld b,0
.get:   call get_data
        ld (hl),a
        inc hl
        djnz .get
        ld hl,msg_blank
        call show
        jp IPL

; Send command A: raise ATN, wait for the unit to be ready, then send.
put_cmd:
        push af
        ld a,ATN_ON
        out (PPI_CTL),a
.rfd:   in a,(PPI_C)
        and U_RFD
        jr z,.rfd
        ld a,ATN_OFF
        out (PPI_CTL),a
        pop af
        jr put_now

; Send A.
put_data:
        push af
.rfd:   in a,(PPI_C)
        and U_RFD
        jr z,.rfd
        pop af
put_now:
        out (PPI_B),a
        ld a,DAV_ON
        out (PPI_CTL),a
.dac:   in a,(PPI_C)
        and U_DAC
        jr z,.dac
        ld a,DAV_OFF
        out (PPI_CTL),a
.ndac:  in a,(PPI_C)
        and U_DAC
        jr nz,.ndac
        ret

; Receive a byte into A.
get_data:
        ld a,RFD_ON
        out (PPI_CTL),a
.dav:   in a,(PPI_C)
        and U_DAV
        jr z,.dav
        ld a,RFD_OFF
        out (PPI_CTL),a
        in a,(PPI_A)
        push af
        ld a,DAC_ON
        out (PPI_CTL),a
.ndav:  in a,(PPI_C)
        and U_DAV
        jr nz,.ndav
        ld a,DAC_OFF
        out (PPI_CTL),a
        pop af
        ret

; Show the message at HL (zero-terminated) on the top line, blanking the rest of it.
show:   ld de,TEXT
        ld b,80
.c:     ld a,(hl)
        or a
        jr z,.pad
        ld (de),a
        inc hl
        inc de
        djnz .c
        ret
.pad:   ld a,' '
.p:     ld (de),a
        inc de
        djnz .p
        ret

; About a second at 8MHz.
pause:  ld d,6
.o:     ld bc,0
.i:     dec bc
        ld a,b
        or c
        jr nz,.i
        dec d
        jr nz,.o
        ret

crtc_24k:
        db 0CEh, 93h, 73h, 38h, 13h     ; 80 chars, 20 rows of 20 lines (400-line monitor)
crtc_15k:
        db 0CEh, 93h, 69h, 0BEh, 13h    ; 80 chars, 20 rows of 10 lines (200-line monitor)

msg_insert:
        db "Insert a boot disk in drive 1", 0
msg_boot:
        db "Booting from drive 1", 0
msg_error:
        db "Cannot read the boot sector of drive 1: trying again", 0
msg_blank:
        db 0

        assert $ <= 8000h, "the ROM is 32KB"
