; FM-7 boot ROM (FE00h-FFDFh, and the reset vector at FFFEh), shared by
; boot_bas.asm and boot_dos.asm, which set DOS to 0 or 1 first.
;
; Written for this emulator from the behaviour documented in Fujitsu's FM-7 user's
; manual (system specification, 1.1.8) and the F-BASIC analysis manual ($FE00
; "system reset"):
;
;   BASIC mode: BREAK held -> F-BASIC hot start ($8684). Otherwise drive 0, track 0,
;               sector 1 is read to $0100 (up to 5 tries); read -> jump to $0100
;               (disk mode), no disk or an error -> F-BASIC cold start in ROM mode
;               ($848B with A = 0).
;   DOS mode:   the F-BASIC ROM is off (RAM from 8000h). Track 0, sector 1 is read
;               to $0300 and run from there; without a disk the ROM keeps trying.
;
; Boot programs call the ROM's disk routines through the jumps at its start, with
; X pointing at a request block (RCB) as for the BIOS:
;   +0 request (8 restore, 9 write a sector, 10 read a sector), +1 status (the
;   result is put here), +2 buffer, +4 track, +5 sector, +6 side, +7 drive
;   FE02h  restore            FE05h, FE08h  read or write a sector (by +0)
; They return A = the BIOS error number (0 done, 0Ah not ready, 0Bh write
; protected, 0Ch hard error (seek, record not found, lost data), 0Dh CRC, 0Eh
; other) with the carry set on an error. They do not depend on DP. Each drive's
; head position is kept at FFE1h-FFE4h (FFh: not known yet: restore first).
;
; The interrupt vectors at FFF2h-FFFDh are RAM. In DOS mode they are pointed at an
; RTI here, so a stray interrupt before the software sets its own does no harm. In
; BASIC mode they are pointed at F-BASIC's jumps at 01D1h-01E2h, which the boot
; sector of an F-BASIC disk (read to 0100h) carries, so a program started from it
; gets the IRQ through F-BASIC's handler and its timer hook; without a disk F-BASIC
; sets the jumps itself.

        cpu 6809

FDCST   equ 0FD18h          ; status (read) / command (write)
FDCTRK  equ 0FD19h
FDCSEC  equ 0FD1Ah
FDCDAT  equ 0FD1Bh
FDCSIDE equ 0FD1Ch
FDCDRV  equ 0FD1Dh          ; bits 1-0 drive, bit 7 motor
FDCREQ  equ 0FD1Fh          ; bit 7 DRQ, bit 6 INTRQ

LASTDRV equ 0FFE0h          ; the drive selected last
HEADS   equ 0FFE1h          ; each drive's track (4 bytes)

HOT     equ 08684h          ; F-BASIC hot start
COLD    equ 0848Bh          ; F-BASIC cold start (A = 0: ROM mode)

  if DOS
LOADAT  equ 0300h
  else
LOADAT  equ 0100h
  endif

        org 0FE00h
start:  bra reset
        jmp drstr               ; FE02h
        jmp dskrw               ; FE05h
        jmp dskrw               ; FE08h

reset:
        orcc #50h               ; no interrupts
        lds #0FC7Fh             ; below the shared RAM window
        clra
        tfr a,dp
        ; the RAM vectors: SWI3 SWI2 FIRQ IRQ SWI NMI
        ldx #0FFF2h
  if DOS
        leay noint,pcr
.vec:   sty ,x++
        cmpx #0FFFEh
        bne .vec
  else
        ; F-BASIC's jumps at 01D1h-01E2h, which a boot sector read to 0100h
        ; brings with it (RTI, JMP D2FCh for the IRQ, JMP C952h for the FIRQ)
        leay vecs,pcr
.vec:   ldd ,y++
        std ,x++
        cmpx #0FFFEh
        bne .vec
  endif
        ldd #0FFFFh             ; no head position known
        std HEADS
        std HEADS+2
        clr LASTDRV
  if DOS == 0
        lda 0FD04h              ; bit 1 = 0 while BREAK is held
        bita #02h
        bne boot
        jmp HOT
  endif
boot:
        ldb #5                  ; tries
.try:   pshs b
        leax iplrcb,pcr
        lbsr dskrw
        puls b
        bcc .run
        decb
        bne .try
  if DOS
        ldb #5                  ; no disk yet: go on trying
        bra .try
  else
        clra                    ; ROM mode
        jmp COLD
  endif
.run:   jmp LOADAT

iplrcb: fcb 10, 0
        fdb LOADAT
        fcb 0, 1, 0, 0

; ---------------------------------------------------------------- disk routines
; RCB 8: restore the drive's head
drstr:  pshs b,u
        pshs cc
        orcc #50h
        clra
        ldb ,x
        cmpb #8
        bne .end
        ldb 7,x                 ; forget where the head is: drvsel restores
        andb #03h
        ldu #HEADS
        lda #0FFh
        sta b,u
        lbsr drvsel
.end:   lbra finish

; RCB 9 / 10: write / read a sector
dskrw:  lda ,x
        cmpa #9
        beq dwrite
        cmpa #10
        beq dread
        clra                    ; not ours
        orcc #01h
        rts

dread:  pshs b,u
        pshs cc
        orcc #50h
        lbsr prep
        bcs .end
        lda #80h                ; read sector
        sta FDCST
.data:  lda FDCREQ
        bmi .byte
        lsla                    ; INTRQ: the end
        bpl .data
        lbsr type2
.end:   lbra finish
.byte:  lda FDCDAT
        sta ,u+
        bra .data

dwrite: pshs b,u
        pshs cc
        orcc #50h
        lbsr prep
        bcs .end
        lda #0A0h               ; write sector
        sta FDCST
.data:  lda FDCREQ
        bmi .byte
        lsla
        bpl .data
        lbsr type2
.end:   lbra finish
.byte:  lda ,u+
        sta FDCDAT
        bra .data

; The error number of a type II command's status
type2:  ldb FDCST
        clra
        bitb #0FCh
        beq .r
        lda #0Ah
        bitb #80h
        bne .r
        inca
        bitb #40h
        bne .r
        inca
        bitb #14h
        bne .r
        inca
        bitb #08h
        bne .r
        inca
.r:     rts

; Select the RCB's drive (motor on), put its head on the RCB's track and set the
; side and sector: U = the buffer. Carry set and A = the error number on failure.
prep:   bsr drvsel
        bcs .r
        lda 4,x
        cmpa FDCTRK
        beq .on
        sta FDCDAT
        lda #1Bh                ; seek, head loaded, slowest steps
        lbsr type1
        bcs .r
.on:    lda 6,x
        anda #01h
        sta FDCSIDE
        lda 5,x
        sta FDCSEC
        ldu 2,x
        andcc #0FEh
.r:     rts

; Select the RCB's drive with its head position in the FDC's track register,
; restoring the head first if it is not known. Carry set and A = 0Ah if the drive
; is not ready.
drvsel: ldb 7,x
        andb #03h
        stb LASTDRV
        orb #80h                ; motor on
        stb FDCDRV
        lda FDCST
        bmi .nrdy
        andb #03h
        ldu #HEADS
        lda b,u
        cmpa #0FFh
        beq .rst
        sta FDCTRK
        andcc #0FEh
        rts
.rst:   lda #0Bh                ; restore, head loaded, slowest steps
        bra type1
.nrdy:  lda #0Ah
        orcc #01h
        rts

; Run type I command A, remember where the head is now and check the status.
; (A seek across the disk at the slowest steps takes over a second: the wait
; is up to about 5 s, then the command is stopped and it is a seek error.)
type1:  sta FDCST
        pshs b,y
        ldb #8
        ldy #0
.wait:  lda FDCREQ              ; INTRQ
        bita #40h
        bne .done
        leay -1,y
        bne .wait
        decb
        bne .wait
        lda #0D0h               ; (force interrupt)
        sta FDCST
        puls b,y
        lda #0Ch
        orcc #01h
        rts
.done:  puls b,y
        ldb LASTDRV
        ldu #HEADS
        lda FDCTRK
        sta b,u
        ldb FDCST
        clra
        bitb #98h
        beq .ok
        lda #0Ah
        bitb #80h
        bne .err
        lda #0Ch
        bitb #10h
        bne .err
        inca
.err:   orcc #01h
        rts
.ok:    andcc #0FEh
        rts

; The end of a request: A to the RCB's status, interrupts as they were, carry set
; if A is not 0.
finish: sta 1,x
        puls cc
        tsta
        beq .ok
        orcc #01h
        puls b,u,pc
.ok:    andcc #0FEh
        puls b,u,pc

noint:  rti
  if DOS == 0
vecs:   fdb 01D1h, 01D4h, 01E0h, 01DDh, 01D7h, 01DAh
  endif

        assert $ <= 0FFE0h, "the boot ROM ends at FFDFh"

        org 0FFFEh
        fdb start
