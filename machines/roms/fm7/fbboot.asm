; The boot sector of a Fake-BASIC system disk (fbboot.rom: track 0, side 0, sector
; 1). The boot ROM reads it to 0100h and jumps there in BASIC mode.
;
; If the F-BASIC ROM is the compatible one this disk was made for (its stamp at
; FBF4h, "FAKE" at FBF6h), the disk BASIC (fbdisk.asm) is read from the system
; sectors (side 0 sectors 2, 4-16, then side 1 sectors 1-16) to DSKBASE and the
; ROM's cold start runs with it (DISK mode). Otherwise, or on a read error, the
; cold start runs in ROM mode.

        include "fbdisk.asm"
        output 0100h, 01FFh

        org 0100h
boot:   ldd 0FBF6h
        cmpd #4641h             ; "FA"
        bne rommode
        ldd 0FBF8h
        cmpd #4B45h             ; "KE"
        bne rommode
        ldd 0FBF4h
        cmpd #ROMSTAMP
        bne rommode
        ldu #DSKBASE
        ldb #NSYS
.l:     stu brcb+2
        ldx #brcb
        jsr BDISK               ; (B, U kept)
        bcs rommode
        leau 256,u
        lda brcb+5              ; the next system sector
        inca
        cmpa #3                 ; (the ID sector)
        bne .n
        tst brcb+6
        bne .n
        inca
.n:     cmpa #17
        bne .s
        lda #1
        inc brcb+6
.s:     sta brcb+5
        decb
        bne .l
        lda #1
        ldx #install
        jmp 848Bh
rommode:
        clra
        jmp 848Bh

brcb:   fcb 10, 0               ; read
        fdb 0
        fcb 0, 2, 0, 0          ; track 0, sector 2, side 0, drive 0

        assert $ <= 0200h, "the boot sector is 256 bytes"
