| The boot part of a stand-in X68000 SCSI ROM (SCSIINROM.DAT / SCSIEXROM.DAT),
| written for this emulator. tools/make_x68k_scsirom.py puts these bytes at the
| ROM's start and the SCSI IOCS ($F5 _SCSIDRV) that Human68k 3.02's FORMAT.X
| carries at ROM + 400h, and fills in the absolute addresses (the ROM's base:
| FC0000h inside, EA0020h on the CZ-6BS1 board).
|
| Assemble (GNU binutils for m68k):
|   m68k-none-elf-as -m68000 -o x68k_scsirom.o x68k_scsirom.s
|   m68k-none-elf-ld -Ttext=0 -e 0 -o x68k_scsirom.elf x68k_scsirom.o
|   m68k-none-elf-objcopy -O binary x68k_scsirom.elf x68k_scsirom.bin
|
| The ROM, as the IPL ROM and Human68k look at it:
|   +00h  8 long words: the boot routine, for SCSI IDs 0-7 (the IPL boots ID n
|         through +4n, and _BOOTINF then gives that address back)
|   +20h  the initialisation routine (the IPL calls it before it boots)
|   +24h  'SCSIIN' or 'SCSIEX'
|   +6Ch  'SCSI', the device installer, its parameter (the IOCS's entry),
|   +78h  'Human68k', and at +80h the boot routine: Human68k checks these words
|         before the boot routine and calls the installer for the drivers
|   +400h the IOCS, its SPC's base at +534h
|
| Boot: TEST UNIT READY (REQUEST SENSE after a check condition), READ CAPACITY
| (256, 512 or 1024 bytes a block), the disk's first 2KB to 2000h: 'X68SCSI1'
| and the disk IPL at 400h (a BRA), which runs at 2000h with d4 = the SCSI ID.
| A disk it cannot boot returns to the IPL ROM with d0 = -1.
|
| The installer (Human68k: d2 = the partitions so far << 16 | the first ID to
| look at, a1 = where a driver goes): the next disk from that ID on that holds
| 'X68SCSI1' and a partition table ('X68K'): its SCSI driver (the disk's 3000h
| bytes from C00h) goes to a1, its headers' pointers made absolute, and the last
| header's byte 16h set to the Human68k partitions counted so far (on the disk
| booted from, up to the one that boots: Human68k takes it for the boot drive).
| Returns d2 = the partitions << 16 | the ID + 1 (the driver's own ID + 1), or
| -1 when no disk is left.

        .equ    IOCS_OFF, 0x400
        .equ    IOCS_ENTRY, IOCS_OFF + 0x138
        .equ    IOCS_SPC, IOCS_OFF + 0x134
        .equ    SRAM_MAGIC, 0xED006F
        .equ    SRAM_MODE, 0xED0070
        .equ    SRAM_SASI, 0xED0071
        .equ    SRAM_WE, 0xE8E00D
        .equ    VEC_SCSIDRV, 0x400 + 0xF5 * 4

        .text
rom:
        .long   boot, boot, boot, boot, boot, boot, boot, boot
        .long   init
        .ascii  "SCSIIN"
        .word   0
title:
        .ascii  "SCSI ROM (RetroPCEmu stand-in) 1.00"
        .byte   0
        .org    0x6C
        .ascii  "SCSI"
        .long   install
        .long   rom + IOCS_ENTRY
        .ascii  "Human68k"

| ------------------------------------------------------------------ boot

        .org    0x80
boot:
        moveq   #-114, %d0              | _BOOTINF: this routine's handle
        trap    #15
        andi.l  #0xFFFFFF, %d0
        lea     rom(%pc), %a0
        sub.l   %a0, %d0
        lsr.l   #2, %d0
        cmpi.l  #8, %d0
        bcc     bfail
        move.l  %d0, %d4
        bsr     init
        lea     0x2000, %a1
        bsr     probe
        bne     bfail
        moveq   #0, %d2                 | blocks 0- : the first 2KB
        moveq   #8, %d3
        lsr.l   %d5, %d3
        moveq   #0x21, %d1              | S_READ
        moveq   #-11, %d0
        trap    #15
        tst.l   %d0
        bne     bfail
        cmpi.l  #0x58363853, (%a1)      | 'X68S'
        bne     bfail
        cmpi.l  #0x43534931, 4(%a1)     | 'CSI1'
        bne     bfail
        lea     0x400(%a1), %a0
        cmpi.b  #0x60, (%a0)            | the disk IPL starts with a BRA
        bne     bfail
        move.w  #255, %d0
1:      move.l  (%a0)+, (%a1)+
        dbra    %d0, 1b
        lea     0x2000, %a1
        moveq   #0, %d0
        jmp     (%a1)
bfail:
        moveq   #-1, %d0
        rts

| ------------------------------------------------------------------ init

| The IOCS call $F5 to the IOCS in this ROM; the SRAM's SCSI settings when they
| are not there yet (the SPC inside: ID 7, or the board's: also ID 7); the SPC
| reset, its ID set, interrupts off (the IOCS polls).
init:
        movem.l %d0/%a1/%a6, -(%sp)
        lea     rom + IOCS_ENTRY(%pc), %a1
        move.l  %a1, VEC_SCSIDRV
        movea.l rom + IOCS_SPC(%pc), %a6
        cmpi.b  #0x56, SRAM_MAGIC
        beq.s   2f
        move.b  #0x31, SRAM_WE
        moveq   #0x07, %d0
        cmpa.l  #0xE96020, %a6
        beq.s   1f
        moveq   #0x0F, %d0
1:      move.b  %d0, SRAM_MODE
        clr.b   SRAM_SASI
        move.b  #0x56, SRAM_MAGIC
        clr.b   SRAM_WE
2:      move.b  #0x90, 3(%a6)           | SCTL: reset, arbitration on
        move.b  SRAM_MODE, %d0
        andi.b  #7, %d0
        move.b  %d0, 1(%a6)             | BDID
        clr.b   5(%a6)                  | SCMD
        clr.b   17(%a6)                 | PCTL
        clr.b   23(%a6)                 | TEMP
        clr.b   25(%a6)                 | TCH
        clr.b   27(%a6)                 | TCM
        clr.b   29(%a6)                 | TCL
        move.b  #0x10, 3(%a6)           | SCTL: running, no interrupts
        movem.l (%sp)+, %d0/%a1/%a6
        rts

| ------------------------------------------------------------------ probe

| The disk at ID d4: ready (with up to 20 tries), and its block size. a1: 18
| bytes to use. Returns d0 = 0 and d5 = 0 / 1 / 2 (256 / 512 / 1024 bytes a
| block), or d0 not 0 (Z clear).
probe:
        movem.l %d1/%d3/%d7, -(%sp)
        moveq   #19, %d7
1:      moveq   #0x24, %d1              | S_TESTUNIT
        moveq   #-11, %d0
        trap    #15
        tst.l   %d0
        beq.s   3f
        cmpi.l  #-1, %d0                | nobody answers
        beq.s   pfail
        cmpi.l  #2, %d0
        bne.s   2f
        moveq   #18, %d3                | check condition: take the sense
        moveq   #0x2C, %d1              | S_REQUEST
        moveq   #-11, %d0
        trap    #15
2:      dbra    %d7, 1b
        bra.s   pfail
3:      moveq   #0x25, %d1              | S_READCAP
        moveq   #-11, %d0
        trap    #15
        tst.l   %d0
        bne.s   pfail
        move.l  4(%a1), %d0
        moveq   #0, %d5
        cmpi.l  #256, %d0
        beq.s   4f
        moveq   #1, %d5
        cmpi.l  #512, %d0
        beq.s   4f
        moveq   #2, %d5
        cmpi.l  #1024, %d0
        bne.s   pfail
4:      moveq   #0, %d0
        movem.l (%sp)+, %d1/%d3/%d7
        rts
pfail:
        moveq   #-1, %d0
        movem.l (%sp)+, %d1/%d3/%d7
        rts

| ------------------------------------------------------------------ install

install:
        movem.l %d0-%d1/%d3-%d7/%a0-%a6, -(%sp)
        movea.l %a1, %a2
        moveq   #-1, %d7                | the ID booted from, if this ROM booted
        moveq   #-114, %d0              | _BOOTINF
        trap    #15
        andi.l  #0xFFFFFF, %d0
        lea     rom(%pc), %a0
        sub.l   %a0, %d0
        lsr.l   #2, %d0
        cmpi.l  #8, %d0
        bcc.s   1f
        move.l  %d0, %d7
        bra.s   2f
1:      tst.w   %d2                     | not booted from SCSI: set up first
        bne.s   2f
        bsr     init
2:      move.l  %d2, %d6                | d6: partitions << 16 | the next ID
inext:
        moveq   #0, %d4
        move.w  %d6, %d4
        cmpi.w  #8, %d4
        bcc     idone
        move.b  SRAM_MODE, %d0          | not the SPC's own ID
        andi.b  #7, %d0
        cmp.b   %d0, %d4
        beq     iskip
        movea.l %a2, %a1
        bsr     probe
        bne     iskip
        moveq   #0, %d2                 | the disk's first 16KB
        moveq   #64, %d3
        lsr.l   %d5, %d3
        moveq   #0x21, %d1              | S_READ
        moveq   #-11, %d0
        trap    #15
        tst.l   %d0
        bne     iskip
        cmpi.l  #0x58363853, (%a2)      | 'X68SCSI1'
        bne     iskip
        cmpi.l  #0x43534931, 4(%a2)
        bne     iskip
        cmpi.l  #0x5836384B, 0x800(%a2) | 'X68K': the partition table
        bne     iskip
        cmpi.l  #0x01534348, 0xC0E(%a2) | the driver: $01 'SCHDISK'
        bne     iskip
| count the partitions Human68k uses: named 'Human68k', not marked unusable
        swap    %d6
        lea     0x810(%a2), %a0
        moveq   #14, %d1
3:      cmpi.l  #0x48756D61, (%a0)      | 'Huma'
        bne.s   5f
        cmpi.l  #0x6E36386B, 4(%a0)     | 'n68k'
        bne.s   5f
        btst    #0, 8(%a0)
        bne.s   5f
        cmp.w   %d7, %d4                | past the disk booted from: none
        bhi.s   5f
        bcs.s   4f
        tst.b   8(%a0)                  | the disk booted from: up to its boot
        bne.s   4f                      | partition
        addq.w  #1, %d6
        bra.s   6f
4:      addq.w  #1, %d6
5:      lea     16(%a0), %a0
        dbra    %d1, 3b
6:      swap    %d6
| the driver down to a2, its pointers made absolute
        lea     0xC00(%a2), %a0
        movea.l %a2, %a1
        move.w  #0x3400 / 4 - 1, %d1
7:      move.l  (%a0)+, (%a1)+
        dbra    %d1, 7b
        move.l  %a2, %d0
        movea.l %a2, %a0
8:      add.l   %d0, 6(%a0)
        add.l   %d0, 10(%a0)
        moveq   #-1, %d1
        cmp.l   (%a0), %d1
        beq.s   9f
        add.l   %d0, (%a0)
        movea.l (%a0), %a0
        bra.s   8b
9:      move.l  %d6, %d1
        swap    %d1
        move.b  %d1, 0x16(%a0)
        move.l  %d6, %d2
        addq.w  #1, %d2
        movem.l (%sp)+, %d0-%d1/%d3-%d7/%a0-%a6
        rts
iskip:
        addq.w  #1, %d6
        bra     inext
idone:
        moveq   #-1, %d2
        movem.l (%sp)+, %d0-%d1/%d3-%d7/%a0-%a6
        rts

        .org    IOCS_OFF
