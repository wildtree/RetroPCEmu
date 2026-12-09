; DFMCD: the formatting helper of the Fake-BASIC system disk, written for this
; emulator to the interface the F-BASIC grammar manual (3.3.1, 3.3.2) gives the
; one SYSDSK calls: loaded at 5000h (LOADM "DFMCD") and run there (EXEC &H5000)
; with the drive (0-3) at 5401h, it formats that disk (40 cylinders, 2 sides, 16
; sectors of 256 bytes, numbered in order: no interleave) and leaves 0 at 5400h,
; or the disk BIOS's error number (0Ah not ready, 0Bh write protected).
; The FDC is driven directly (seek, WRITE TRACK) after the boot ROM's restore,
; and the boot ROM's record of where each drive's head is (FFE1h) kept.

        cpu 6809

BRESTR  equ 0FE02h          ; the boot ROM: restore (RCB 8)
HEADS   equ 0FFE1h          ; each drive's track
FDCST   equ 0FD18h
FDCDAT  equ 0FD1Bh
FDCSIDE equ 0FD1Ch
FDCREQ  equ 0FD1Fh          ; bit 7 DRQ, bit 6 INTRQ

DFERR   equ 5400h           ; out: 0 or the error
DFDRV   equ 5401h           ; in: the drive

        org 5000h
dfmcd:  clr DFERR
        lda #8                  ; restore (and select, motor on)
        sta rcb
        lda DFDRV
        anda #03h
        sta rcb+7
        ldx #rcb
        jsr BRESTR
        bcs .err
        pshs cc
        orcc #50h
        clr cyl
.cy:    lda cyl                 ; seek
        beq .s
        sta FDCDAT
        lda #1Bh
        sta FDCST
.w:     lda FDCREQ
        bita #40h
        beq .w
        ldx #HEADS
        ldb rcb+7
        lda cyl
        sta b,x
.s:     clr side
.sd:    bsr wtrack
        bcs .wp
        inc side
        lda side
        cmpa #2
        blo .sd
        inc cyl
        lda cyl
        cmpa #40
        blo .cy
        puls cc,pc
.wp:    puls cc
.err:   sta DFERR
        rts

; WRITE TRACK of cylinder cyl, side side: carry set and A = 0Bh if the disk is
; write protected
wtrack: lda side
        sta FDCSIDE
        lda #1
        sta sec
        lda #0F0h               ; WRITE TRACK
        sta FDCST
        lda #4Eh                ; the gap before the first sector
        ldy #32
        bsr wrun
.sec:   ldu #ftmpl
.r:     ldb ,u+                 ; a run: count, byte (count 0: a field)
        beq .f
        clra
        tfr d,y
        lda ,u+
        bsr wrun
        bra .r
.f:     ldb ,u+
        beq .nx
        lda cyl                 ; 1 the cylinder, 2 the side, 3 the sector
        decb
        beq .one
        lda side
        decb
        beq .one
        lda sec
.one:   ldy #1
        bsr wrun
        bra .r
.nx:    inc sec
        lda sec
        cmpa #17
        blo .sec
        lda #4Eh                ; to the end of the track
        ldy #0
        bsr wrun
        lda FDCST
        bita #40h
        bne .wp
        andcc #0FEh
        rts
.wp:    lda #0Bh
        orcc #01h
        rts

; Y bytes A (Y = 0: until INTRQ) to WRITE TRACK; it ends at INTRQ
wrun:   ldb FDCREQ
        bmi .p
        bitb #40h
        beq wrun
        rts
.p:     sta FDCDAT
        leay -1,y
        bne wrun
        rts

; A sector's fields: runs of (count, byte); (0, n) the ID field n (1 the cylinder,
; 2 the side, 3 the sector); (0, 0) the end. F5h writes A1h, F7h the CRC.
ftmpl:  fcb 12, 00h, 3, 0F5h, 1, 0FEh, 0, 1, 0, 2, 0, 3, 1, 01h, 1, 0F7h
        fcb 22, 4Eh, 12, 00h, 3, 0F5h, 1, 0FBh, 128, 0E5h, 128, 0E5h
        fcb 1, 0F7h, 54, 4Eh, 0, 0

rcb:    fcb 0, 0
        fdb 0
        fcb 0, 0, 0, 0
cyl:    fcb 0
side:   fcb 0
sec:    fcb 0
