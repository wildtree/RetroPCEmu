; MCOPY: the copying helper of the Fake-BASIC system disk, written for this
; emulator to the interface the F-BASIC grammar manual (3.3.1, 3.3.3) gives the
; one VOLCOPY calls: loaded at 2000h (LOADM "MCOPY"), with
;   2000h  EXEC: read two tracks (cylinders 2008h and the next, both sides: 64
;          sectors) of drive 2006h into memory
;   2003h  EXEC: write them to drive 2007h
;   2006h  the source drive, 2007h the destination drive, 2008h the first track
;   2009h  out: 0, or the disk BIOS's error number (FFh: the memory it needs,
;          2100h-60FFh, goes past what BASIC may give the user)
; The sectors go through the boot ROM's routine (FE08h).

        cpu 6809

BDISK   equ 0FE08h          ; the boot ROM: read / write a sector (RCB 10 / 9)
USRTOP  equ 059Dh           ; Fake-BASIC: the last byte BASIC may give the user
BUF     equ 2100h           ; the two tracks
BUFEND  equ BUF+64*256

        org 2000h
        jmp rd
        jmp wr
drv1:   fcb 0
drv2:   fcb 1
trk:    fcb 0
err:    fcb 0

rd:     lda #10
        ldb drv1
        bra go
wr:     lda #9
        ldb drv2
go:     sta rcb
        andb #03h
        stb rcb+7
        clr err
        ldd USRTOP              ; room?
        cmpd #BUFEND-1
        blo .no
        lda trk
        cmpa #38
        bhi .no
        sta rcb+4
        ldx #BUF
        stx rcb+2
.t:     clr rcb+6               ; the side
.sd:    lda #1                  ; the sector
        sta rcb+5
.sc:    ldx #rcb
        jsr BDISK
        bcs .e
        inc rcb+2               ; the next 256 bytes
        inc rcb+5
        lda rcb+5
        cmpa #17
        blo .sc
        inc rcb+6
        lda rcb+6
        cmpa #2
        blo .sd
        inc rcb+4
        lda rcb+4
        suba trk
        cmpa #2
        blo .t
        rts
.no:    lda #0FFh
.e:     sta err
        rts

rcb:    fcb 0, 0
        fdb 0
        fcb 0, 0, 0, 0
