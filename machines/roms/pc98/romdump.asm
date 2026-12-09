; ROM dump disk for the PC-9801 / PC-9821: boot it from a 1.44MB floppy disk, and it
; writes the machine's ROMs into files on the same disk (FAT12, readable on a PC).
; `cargo run -p emu-modules --bin pc98_romdisk -- ROMDUMP.IMG` makes the image.
;
; The disk: sector 0 is this boot sector (a FAT12 BPB, then the IPL), sectors 1-32
; (reserved sectors) the dumper. The files are made by the image builder from the
; table below, each in consecutive sectors, with its final size, so the dumper
; writes sectors only: the FAT and the directory never change.
;
; What it saves, in this order (each file is written before the next step, and
; RESULT.TXT after each, so a hang leaves what was done):
;   WORKAREA.BIN  0000:0000-05FF (vectors, the BIOS work area)
;   MEMSW.BIN     A3FE0h-A3FFFh (the memory switches)
;   BIOS.ROM      E8000h-FFFFFh as the CPU sees it (on a 386 or later 9821 the
;                 BIOS may run from shadow RAM: this is that copy)
;   SOUND.ROM     CC000h-CFFFFh (the sound BIOS)
;   FONT.ROM      the character generator through ports A1h/A3h/A5h/A9h, in the
;                 layout of FONT.ROM: 0000h 8 x 8 (not readable: zero), 0800h 8 x 16
;                 ANK, 1800h the 16 x 16 characters of JIS rows 21h-7Ch
;   EXTROM.BIN    C0000h-DFFFFh (expansion ROMs: sound, IDE, the 9821's BIOS)
;   BANK0-7.BIN   with a 386 or later CPU only: the ROM's eight 32KB banks, selected
;                 by port 043Fh (E0h + 2n) and read at FFFF8000h (the top of the 4GB
;                 space, past the shadow RAM); bank 4 is ITF, 5 N88-BASIC(86), 6-7
;                 the BIOS. The bank shown before is put back.
; Then it stops; take the disk out and turn the machine off.

        cpu     v30

LOADSEG         equ 1FE0h           ; where the BIOS loads the boot sector
RESV            equ 33              ; reserved sectors: this boot sector and the dumper
DATA_LBA        equ 65              ; RESV + 2 FATs x 9 + 14 for the root directory
SPT             equ 18
BOUNCE          equ 3000h           ; 9KB a track, never across 64KB
BIG             equ 4000h           ; FONT.ROM / the banks: 40000h-7FFFFh
SNAP            equ 8000h           ; the bank shown at the start: 80000h-87FFFh
LOGSIZE         equ 4096

; ================================================================ boot sector
        org     0
        jmp     short ipl
        nop
        db      "ROMDUMP "
        dw      512                 ; bytes a sector
        db      1                   ; sectors a cluster
        dw      RESV
        db      2                   ; FATs
        dw      224                 ; root entries
        dw      2880                ; sectors
        db      0F0h                ; media
        dw      9                   ; sectors a FAT
        dw      SPT
        dw      2                   ; heads
        dw      0, 0                ; hidden sectors
        dw      0, 0                ; sectors (32 bits)
        db      0, 0, 29h
        dw      9821h, 1998h        ; serial number
        db      "ROMDUMP    "
        db      "FAT12   "
ipl:    jmp     far LOADSEG:ipl2
ipl2:   cli
        mov     ax, cs
        mov     ds, ax
        mov     ax, 1000h
        mov     ss, ax
        mov     sp, 0FC00h          ; up to 1FC00h, below this sector
        sti
        cld
        xor     ax, ax
        mov     es, ax
        mov     al, [es:0584h]      ; DISK_BOOT: the drive we came from
        mov     [da], al
        mov     ax, LOADSEG
        mov     es, ax
        mov     word [lba], 1
        mov     word [dst], 200h
.next:  mov     byte [tries], 4
.again: mov     ax, [lba]
        call    chs
        mov     bx, 512
        mov     ch, 2
        mov     bp, [dst]
        mov     al, [da]
        mov     ah, 56h             ; read, MFM, seek
        int     1Bh
        jnc     .ok
        mov     al, [da]
        mov     ah, 07h             ; recalibrate, and again
        int     1Bh
        dec     byte [tries]
        jnz     .again
        mov     si, msg_iplerr
        xor     di, di
.err:   lodsb
        or      al, al
        jz      .halt
        push    es
        mov     bx, 0A000h
        mov     es, bx
        xor     ah, ah
        stosw
        pop     es
        jmp     .err
.halt:  hlt
        jmp     .halt
.ok:    add     word [dst], 512
        inc     word [lba]
        cmp     word [lba], RESV
        jb      .next
        jmp     main

; LBA AX: CL = cylinder, DH = head, DL = sector
chs:    push    bx
        xor     dx, dx
        mov     bx, SPT
        div     bx
        push    dx
        xor     dx, dx
        mov     bx, 2
        div     bx
        mov     cl, al
        mov     dh, dl
        pop     ax
        inc     al
        mov     dl, al
        pop     bx
        ret

da:         db  0
tries:      db  0
lba:        dw  0
dst:        dw  0
msg_iplerr: db  "ROMDUMP: cannot read the disk", 0

        assert  $ <= 510
        ds      510 - $, 0
        db      55h, 0AAh

; ================================================================ the dumper
; 1FE0:0200h on. The file table first: the image builder reads it.
        db      "ROMDUMP1"
        dw      (files_end - files) / 19
; name (8.3, 11 bytes), size (32 bits; 0: README.TXT, the builder's text), first
; sector, sectors
files:
f_readme:   db  "README  TXT"
            dw  0, 0, DATA_LBA, 8
f_result:   db  "RESULT  TXT"
            dw  LOGSIZE, 0, DATA_LBA + 8, 8
f_work:     db  "WORKAREABIN"
            dw  600h, 0, DATA_LBA + 16, 3
f_msw:      db  "MEMSW   BIN"
            dw  32, 0, DATA_LBA + 19, 1
f_bios:     db  "BIOS    ROM"
            dw  8000h, 1, DATA_LBA + 20, 192
f_sound:    db  "SOUND   ROM"
            dw  4000h, 0, DATA_LBA + 212, 32
f_font:     db  "FONT    ROM"
            dw  6800h, 4, DATA_LBA + 244, 564
f_ext:      db  "EXTROM  BIN"
            dw  0, 2, DATA_LBA + 808, 256
f_bank:     db  "BANK0   BIN"
            dw  8000h, 0, DATA_LBA + 1064, 64
            db  "BANK1   BIN"
            dw  8000h, 0, DATA_LBA + 1128, 64
            db  "BANK2   BIN"
            dw  8000h, 0, DATA_LBA + 1192, 64
            db  "BANK3   BIN"
            dw  8000h, 0, DATA_LBA + 1256, 64
            db  "BANK4   BIN"
            dw  8000h, 0, DATA_LBA + 1320, 64
            db  "BANK5   BIN"
            dw  8000h, 0, DATA_LBA + 1384, 64
            db  "BANK6   BIN"
            dw  8000h, 0, DATA_LBA + 1448, 64
            db  "BANK7   BIN"
            dw  8000h, 0, DATA_LBA + 1512, 64
files_end:
        assert  DATA_LBA + 1576 <= 2880

E_SIZE  equ 11
E_LBA   equ 15

main:
        ; the log: spaces, CR LF at the end
        push    ds
        pop     es
        mov     di, logbuf
        mov     cx, LOGSIZE
        mov     al, 20h
        rep stosb
        mov     word [logbuf + LOGSIZE - 2], 0A0Dh
        mov     word [logpos], logbuf
        call    cls
        mov     si, msg_title
        call    puts
        call    newline
        mov     si, msg_drive
        call    puts
        mov     al, [da]
        call    hex8
        call    newline
        call    cpu_type
        mov     [cpu], al
        mov     si, msg_cpu
        call    puts
        mov     al, [cpu]
        add     al, '0'
        call    putc
        mov     si, msg_cpu2
        call    puts
        call    newline
        call    save_log

        ; ---- the plain copies
        mov     si, f_work
        xor     ax, ax
        xor     dx, dx
        call    dump
        mov     si, f_msw
        mov     ax, 3FE0h
        mov     dx, 0Ah
        call    dump
        mov     si, f_bios
        mov     ax, 8000h
        mov     dx, 0Eh
        call    dump
        mov     si, f_sound
        mov     ax, 0C000h
        mov     dx, 0Ch
        call    dump
        ; ---- the font
        call    read_font
        mov     si, f_font
        xor     ax, ax
        mov     dx, 4
        call    dump
        ; ---- the expansion ROMs
        mov     si, f_ext
        xor     ax, ax
        mov     dx, 0Ch
        call    dump
        ; ---- the banks
        cmp     byte [cpu], 3
        jae     .banks
        mov     si, msg_nobank
        call    puts
        call    newline
        jmp     .done
.banks: call    read_banks
        mov     si, f_bank
        xor     ax, ax
        mov     dx, 4
        mov     cx, 8
.b:     push    cx
        push    ax
        push    dx
        call    dump
        pop     dx
        pop     ax
        pop     cx
        add     si, 19
        add     ax, 8000h
        adc     dx, 0
        loop    .b
.done:  mov     si, msg_done
        call    puts
        call    newline
        call    save_log
        cli
.h:     hlt
        jmp     .h

; ---------------------------------------------------------------- one file
; SI = its table entry, DX:AX = linear address of the data. Prints and logs
; "NAME  addr  OK sum xxxx" or the error.
dump:   push    si
        mov     [src], ax
        mov     [src+2], dx
        mov     bx, [cur]           ; NAME.EXT, then up to column 13
        mov     cx, 8
.n:     lodsb
        cmp     al, 20h
        je      .s
        call    putc
.s:     loop    .n
        mov     al, '.'
        call    putc
        mov     cx, 3
.e:     lodsb
        call    putc
        loop    .e
.pad:   call    space
        mov     ax, [cur]
        sub     ax, bx
        cmp     ax, 26
        jb      .pad
        mov     al, [src+2]
        call    hex4
        mov     ax, [src]
        call    hex16
        call    space
        pop     si
        push    si
        call    write_file
        jc      .err
        mov     si, msg_ok
        call    puts
        mov     ax, [sum]
        call    hex16
        jmp     .x
.err:   mov     si, msg_err
        call    puts
        mov     al, ah
        call    hex8
.x:     call    newline
        call    save_log
        pop     si
        ret

; RESULT.TXT from the log
save_log:
        push    si
        mov     ax, LOADSEG
        mov     dx, ax
        mov     cl, 12
        shr     dx, cl
        mov     cl, 4
        shl     ax, cl
        add     ax, logbuf
        adc     dx, 0
        mov     [src], ax
        mov     [src+2], dx
        mov     si, f_result
        call    write_file
        pop     si
        ret

; write the file of entry SI from linear [src], its size: CF and AH on an error.
; [sum] = the 16-bit sum of its bytes.
write_file:
        mov     ax, [si+E_SIZE]
        mov     [left], ax
        mov     ax, [si+E_SIZE+2]
        mov     [left+2], ax
        mov     ax, [si+E_LBA]
        mov     [lba], ax
        mov     word [sum], 0
.chunk: mov     ax, [left]
        or      ax, [left+2]
        jnz     .more
        clc
        ret
.more:  ; sectors to the end of this track
        mov     ax, [lba]
        xor     dx, dx
        mov     bx, SPT
        div     bx
        mov     ax, SPT
        sub     ax, dx
        mov     [nsec], ax
        mov     cl, 9
        shl     ax, cl              ; bytes
        cmp     word [left+2], 0
        jne     .full
        cmp     ax, [left]
        jbe     .full
        mov     ax, [left]          ; the last piece
        mov     bx, ax
        add     bx, 511
        mov     cl, 9
        shr     bx, cl
        mov     [nsec], bx
.full:  mov     [count], ax
        call    fill_bounce
        ; write [nsec] sectors at [lba]
        mov     byte [tries], 4
.w:     mov     ax, [nsec]
        mov     cl, 9
        shl     ax, cl
        push    ax
        mov     ax, [lba]
        call    chs
        pop     bx                  ; bytes
        mov     ch, 2
        mov     ax, BOUNCE
        mov     es, ax
        xor     bp, bp
        mov     al, [da]
        mov     ah, 55h             ; write, MFM, seek
        int     1Bh
        jnc     .wok
        push    ax
        mov     al, [da]
        mov     ah, 07h
        int     1Bh
        pop     ax
        dec     byte [tries]
        jnz     .w
        stc
        ret
.wok:   mov     ax, [count]
        add     [src], ax
        adc     word [src+2], 0
        sub     [left], ax
        sbb     word [left+2], 0
        mov     ax, [nsec]
        add     [lba], ax
        jmp     .chunk

; [count] bytes from linear [src] to BOUNCE:0, zeros after them to [nsec] x 512;
; adds them to [sum]
fill_bounce:
        push    ds
        mov     ax, BOUNCE
        mov     es, ax
        xor     di, di
        mov     cx, [nsec]
        mov     ax, cx
        mov     cl, 8
        shl     ax, cl              ; words
        mov     cx, ax
        xor     ax, ax
        rep stosw
        mov     bx, [sum]
        mov     cx, [count]
        mov     ax, [src]
        mov     dx, [src+2]
        mov     si, ax
        and     si, 0Fh
        push    cx
        mov     cl, 4
        shr     ax, cl
        mov     cl, 12
        shl     dx, cl
        or      ax, dx
        pop     cx
        mov     ds, ax
        xor     di, di
        xor     ah, ah
.c:     lodsb
        stosb
        add     bx, ax
        loop    .c
        pop     ds
        mov     [sum], bx
        ret

; ---------------------------------------------------------------- the font
; FONT.ROM at BIG:0000h
read_font:
        mov     si, msg_font
        call    puts
        call    newline
        mov     al, 0Ah             ; code access (KAC off)
        out     68h, al
        ; zero 40000h-8FFFFh
        mov     bx, BIG
.z:     mov     es, bx
        xor     di, di
        mov     cx, 8000h
        xor     ax, ax
        rep stosw
        add     bx, 1000h
        cmp     bx, BIG + 5000h
        jb      .z
        ; ANK 8 x 16 at 0800h
        mov     ax, BIG
        mov     es, ax
        mov     di, 0800h
        xor     al, al
        out     0A3h, al
        xor     bx, bx              ; BL = code
.ank:   mov     al, bl
        out     0A1h, al
        xor     bh, bh
.al:    mov     al, bh
        or      al, 20h
        out     0A5h, al
        in      al, 0A9h
        stosb
        inc     bh
        cmp     bh, 16
        jb      .al
        inc     bl
        jnz     .ank
        ; 16 x 16: rows 21h-7Ch, columns 21h-7Eh; ES:DI = BIG:1800h on
        mov     word [fptr], 1800h
        mov     word [fseg], BIG
        mov     byte [j1], 21h
.row:   mov     al, [j1]
        sub     al, 20h
        out     0A3h, al
        mov     byte [j2], 21h
.col:   mov     al, [j2]
        out     0A1h, al
        les     di, [fptr]
        xor     bh, bh
.kl:    mov     al, bh
        or      al, 20h             ; left half
        out     0A5h, al
        in      al, 0A9h
        mov     [es:di], al
        mov     al, [j1]            ; rows 29h-2Bh are half width: no right half
        sub     al, 29h
        cmp     al, 2
        jbe     .half
        mov     al, bh              ; right half
        out     0A5h, al
        in      al, 0A9h
        mov     [es:di+16], al
.half:  inc     di
        inc     bh
        cmp     bh, 16
        jb      .kl
        ; the next cell: 32 bytes on (normalized to keep the offset small)
        add     word [fptr], 32
        cmp     word [fptr], 8000h
        jb      .nc
        sub     word [fptr], 8000h
        add     word [fseg], 800h
.nc:    inc     byte [j2]
        cmp     byte [j2], 7Fh
        jb      .col
        ; columns 7Fh and 80h of the layout: empty
        add     word [fptr], 64
        cmp     word [fptr], 8000h
        jb      .nr
        sub     word [fptr], 8000h
        add     word [fseg], 800h
.nr:    inc     byte [j1]
        cmp     byte [j1], 7Dh
        jb      .row
        ret

; ---------------------------------------------------------------- the banks
; 386 or later: the eight banks of 043Fh, each 32KB from FFFF8000h, to BIG:0 on
read_banks:
        mov     si, msg_banks
        call    puts
        call    newline
        cli
        out     0F2h, al            ; A20 on
        call    unreal
        ; the bank shown now
        mov     ax, SNAP
        call    copy_top
        xor     bx, bx
.b:     mov     al, bl
        shl     al, 1
        or      al, 0E0h
        mov     dx, 43Fh
        out     dx, al
        mov     ax, bx
        mov     cl, 11
        shl     ax, cl              ; 800h paragraphs a bank
        add     ax, BIG
        call    copy_top
        inc     bx
        cmp     bx, 8
        jb      .b
        ; put back the bank that matches the first copy (EEh, bank 7, if none does)
        mov     byte [back], 0EEh
        xor     bx, bx
.m:     push    ds
        mov     ax, bx
        mov     cl, 11
        shl     ax, cl
        add     ax, BIG
        mov     ds, ax
        mov     ax, SNAP
        mov     es, ax
        xor     si, si
        xor     di, di
        mov     cx, 4000h
        repe cmpsw
        pop     ds
        jne     .nm
        mov     al, bl
        shl     al, 1
        or      al, 0E0h
        mov     [back], al
        jmp     .put
.nm:    inc     bx
        cmp     bx, 8
        jb      .m
.put:   mov     al, [back]
        mov     dx, 43Fh
        out     dx, al
        mov     al, 03h             ; A20 off
        out     0F6h, al
        sti
        mov     si, msg_back
        call    puts
        mov     al, [back]
        call    hex8
        call    newline
        ret

; 32KB from FFFF8000h to AX:0000 (FS: 4GB, base 0)
copy_top:
        push    bx
        mov     es, ax
        xor     di, di
        db      66h, 0BEh           ; mov esi, 0FFFF8000h
        dw      8000h, 0FFFFh
        mov     cx, 2000h
.c:     db      64h, 66h, 67h, 8Bh, 06h     ; mov eax, fs:[esi]
        db      66h, 0ABh                   ; stosd
        db      66h, 83h, 0C6h, 04h         ; add esi, 4
        loop    .c
        pop     bx
        ret

; FS with a 4GB limit and base 0 (interrupts off)
unreal:
        db      0Fh, 01h, 16h       ; lgdt [gdtr]
        dw      gdtr
        db      0Fh, 20h, 0C0h      ; mov eax, cr0
        or      al, 1
        db      0Fh, 22h, 0C0h      ; mov cr0, eax
        jmp     short .pm
.pm:    mov     bx, 8
        db      8Eh, 0E3h           ; mov fs, bx
        and     al, 0FEh
        db      0Fh, 22h, 0C0h      ; mov cr0, eax
        jmp     short .rm
.rm:    xor     bx, bx
        db      8Eh, 0E3h           ; mov fs, bx
        ret

gdtr:   dw      15
        dw      (LOADSEG * 16 + gdt) & 0FFFFh, (LOADSEG * 16 + gdt) >> 16
gdt:    dw      0, 0, 0, 0
        dw      0FFFFh, 0, 9200h, 00CFh     ; data, base 0, 4GB

; AL = 0: 8086 / V30, 2: 80286, 3: 80386 or later
cpu_type:
        pushf
        pop     cx
        mov     ax, cx
        and     ax, 0FFFh
        push    ax
        popf
        pushf
        pop     ax
        and     ax, 0F000h
        cmp     ax, 0F000h
        mov     al, 0
        je      .x
        mov     ax, cx
        or      ax, 7000h
        push    ax
        popf
        pushf
        pop     ax
        test    ax, 7000h
        mov     al, 2
        jz      .x
        mov     al, 3
.x:     push    cx
        popf
        ret

; ---------------------------------------------------------------- output
; to the screen (text VRAM) and the log
cls:    push    es
        mov     ax, 0A000h
        mov     es, ax
        xor     di, di
        mov     cx, 2000
        mov     ax, 20h
        rep stosw
        mov     di, 2000h
        mov     cx, 2000
        mov     ax, 0E1h
        rep stosw
        pop     es
        mov     word [cur], 0
        ret

puts:   lodsb
        or      al, al
        jz      .x
        call    putc
        jmp     puts
.x:     ret

space:  mov     al, 20h
putc:   push    di
        push    es
        push    ax
        mov     di, 0A000h
        mov     es, di
        mov     di, [cur]
        xor     ah, ah
        mov     [es:di], ax
        add     word [cur], 2
        mov     di, [logpos]
        cmp     di, logbuf + LOGSIZE - 2
        jae     .x
        mov     [di], al
        inc     word [logpos]
.x:     pop     ax
        pop     es
        pop     di
        ret

newline:
        push    ax
        push    dx
        push    di
        mov     ax, [cur]
        mov     dl, 160
        div     dl
        inc     al
        cmp     al, 25
        jb      .s
        mov     al, 1               ; the screen is full: from the top again
.s:     mul     dl
        mov     [cur], ax
        mov     di, [logpos]
        cmp     di, logbuf + LOGSIZE - 4
        jae     .x
        mov     word [di], 0A0Dh
        add     word [logpos], 2
.x:     pop     di
        pop     dx
        pop     ax
        ret

hex16:  push    ax
        mov     al, ah
        call    hex8
        pop     ax
hex8:   push    ax
        push    cx
        mov     cl, 4
        shr     al, cl
        pop     cx
        call    hex4
        pop     ax
hex4:   push    ax
        and     al, 0Fh
        add     al, '0'
        cmp     al, '9'
        jbe     .d
        add     al, 7
.d:     call    putc
        pop     ax
        ret

msg_title:  db  "PC-98 ROM dump disk (emu)", 0
msg_drive:  db  "boot drive DA/UA ", 0
msg_cpu:    db  "CPU type ", 0
msg_cpu2:   db  " (0: 8086/V30, 2: 286, 3: 386 or later)", 0
msg_ok:     db  "OK sum ", 0
msg_err:    db  "ERROR ", 0
msg_font:   db  "reading the character generator", 0
msg_banks:  db  "reading the ROM banks (043Fh) at FFFF8000h", 0
msg_back:   db  "bank put back: 043Fh = ", 0
msg_nobank: db  "BANK*.BIN skipped: no 386", 0
msg_done:   db  "done. Take the disk out and turn the machine off.", 0

src:    dw      0, 0
left:   dw      0, 0
count:  dw      0
nsec:   dw      0
sum:    dw      0
cur:    dw      0
logpos: dw      0
cpu:    db      0
back:   db      0
j1:     db      0
j2:     db      0
fptr:   dw      0
fseg:   dw      0

        assert  $ <= RESV * 512
logbuf  equ     (RESV * 512 + 15) & 0FFF0h
