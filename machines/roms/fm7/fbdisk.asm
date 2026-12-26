; The disk BASIC of the F-BASIC V3.0 compatible ROM (fbasic30.asm), written for
; this emulator. fbboot.asm's boot sector reads it from a system disk to DSKLOAD and
; starts the ROM's cold start with it (A = 1, X = install): the ROM then runs in
; DISK mode. It asks how many drives and files there are and puts a FAT buffer for
; each drive and a file control block for each file (and LOAD / SAVE's) before the
; program text, which starts after them.
;
; It follows the behaviour the F-BASIC grammar manual documents for the disk
; statements and the F-BASIC disk format (2D, 40 cylinders x 2 sides x 16 sectors
; of 256 bytes):
;   cylinder 0     boot sector (side 0 sector 1), ID sector (side 0 sector 3, "S"
;                  on a system disk), the system (this code) in the others
;   cylinder 1     FAT (side 0 sector 1), directory (side 0 sector 4 to side 1
;                  sector 16: 29 sectors of 8 entries of 32 bytes)
;   cylinders 2-39 152 clusters of 8 sectors: cluster c is on track c/2+4 (side
;                  = track & 1), sectors (c & 1) * 8 + 1 ...
; FAT: bytes 0-4 a header, byte 5+c cluster c: FFh free, C0h+n the last cluster
; of its file with n+1 sectors used, else the next cluster.
; A directory entry: the name (8, spaces after), 3 zeros, the type (0 BASIC, 1
; data, 2 machine code), FFh ascii / 00h binary, FFh random / 00h sequential, the
; first cluster, zeros. First byte 00h: deleted, FFh: never used (the end).
; An ascii file's text ends with 1Ah.
;
; It joins the ROM through the RAM tables at 01F9h (the statements DSKINI, DSKO$,
; NAME, FIELD, LSET, RSET and the functions DSKF, CVI, CVS, CVD, MKI$, MKS$, MKD$,
; LOC, DSKI$) and the file routines DSKVEC points at (fbasic30.asm's DV_). The
; disk is read and written through the boot ROM's routines (FE02h, FE08h); DSKINI
; formats a disk that has never been (WRITE TRACK) with the FDC itself.

        include "fbasic30.asm"

; The memory map of F-BASIC V3.0 in DISK mode (Fujitsu's technical book, figure 2-1):
; the work area, the file buffers (from where the word at 71D6h says), the text ...
; up to 71D5h, the disk BASIC's code and its fixed work at 71D6h-7FFFh, the ROM. So
; nothing of the disk BASIC's is below 71D6h but the buffers before the text. The
; start code is read below DSKBASE, and gone once the program or CLEAR uses it.
DSKBASE equ 71D6h
DSKLOAD equ 6F00h
        output DSKLOAD, 7FFFh

BRESTR  equ 0FE02h          ; the boot ROM: restore, read / write a sector
BDISK   equ 0FE08h
FDCST   equ 0FD18h
FDCTRK  equ 0FD19h
FDCDAT  equ 0FD1Bh
FDCSIDE equ 0FD1Ch
FDCREQ  equ 0FD1Fh          ; bit 7 DRQ, bit 6 INTRQ

NCLUS   equ 152
NDIRS   equ 29              ; directory sectors
FCBSZ   equ 16+256          ; a file control block
FATSZ   equ 2+NCLUS         ; a drive's FAT: read, changed, the clusters' entries
DEFDRV  equ 4               ; the answers when nothing is typed
DEFFIL  equ 3

; A file control block
F_USE   equ 0               ; 0 free, else 80h + the drive
F_MOD   equ 1               ; 1 input, 2 output, 4 random
F_DIR   equ 2               ; its directory entry (0-231)
F_FCL   equ 3               ; its first cluster
F_CL    equ 4               ; the cluster of the buffer
F_SEC   equ 5               ; the sector in it (0-7)
F_POS   equ 6               ; sequential: the next byte in the buffer
F_REC   equ 7               ; 2: random: the last record (LOC); sequential: sectors
F_EOF   equ 9               ; input: past the last sector
F_LD    equ 10              ; input: the buffer holds the sector; output: it is full
F_ASC   equ 11              ; FFh ascii
F_BUF   equ 16

        org DSKBASE
        fdb BUFS                ; the file buffers
dvtab:  fdb dvopen, dvclose, dvgetc, dvputc, dvpeek, dveof, dvlof, dvfiles
        fdb dvkill, dvget, dvput, dvdrop, dvopfor

dstw:   fcc "DSKIN","I"|80h         ; E8
        fcc "DSKO","$"|80h
        fcc "NAM","E"|80h
        fcc "FIEL","D"|80h
        fcc "LSE","T"|80h
        fcc "RSE","T"|80h           ; ED
        fcb 0
dstj:   fdb dini, dsko, dname, dfield, dlset, drset
dfnw:   fcc "DSK","F"|80h           ; FF AB
        fcc "CV","I"|80h
        fcc "CV","S"|80h
        fcc "CV","D"|80h
        fcc "MKI","$"|80h
        fcc "MKS","$"|80h
        fcc "MKD","$"|80h
        fcc "LO","C"|80h
        fcc "DSKI","$"|80h          ; FF B3
        fcb 0
dfnj:   fdb fdskf, fcvi, fcvs, fcvd, fmki, fmks, fmkd, floc, fdski

; ---------------------------------------------------------------- sectors
; Read (A = 10) or write (A = 9) the sector DRCB names on drive CDRV to / from X.
; The errors are BASIC's (72 not ready, 73 write protected, 53 the others).
dskio:  sta DRCB
        stx DRCB+2
        lda CDRV
        sta DRCB+7
        ldb #3                  ; tries
.t:     pshs b
        ldx #DRCB
        jsr BDISK
        puls b
        bcc .r
        cmpa #0Ah
        beq dmap
        cmpa #0Bh
        beq dmap
        decb
        bne .t
        bra dmap
.r:     rts
; BIOS error A -> BASIC's error
dmap:   ldb #72
        cmpa #0Ah
        beq .e
        incb
        cmpa #0Bh
        beq .e
        ldb #53
.e:     lda #0FFh
        sta DIRK
        lbra error

; Cluster A, sector B (0-7) in it -> DRCB's track, side, sector
clsec:  pshs d
        lsra
        adda #4                 ; the track
        tfr a,b
        lsrb
        stb DRCB+4
        anda #1
        sta DRCB+6
        puls d
        anda #1
        lsla
        lsla
        lsla
        inca
        pshs b
        adda ,s+
        sta DRCB+5
        rts

; The FAT sector / directory sector A (0-28)
fatsec: lda #1
        sta DRCB+4
        sta DRCB+5
        clr DRCB+6
        rts
dsecad: ldb #1
        stb DRCB+4
        cmpa #13
        bhs .s1
        adda #4
        sta DRCB+5
        clr DRCB+6
        rts
.s1:    suba #12
        sta DRCB+5
        lda #1
        sta DRCB+6
        rts

; ---------------------------------------------------------------- FAT
; Drive CDRV's FAT buffer: X = CURFP = it (+0 read, +1 changed, +2 the entries)
fatblk: ldx #FATS
        ldb CDRV
        beq .r
.l:     leax FATSZ,x
        decb
        bne .l
.r:     stx CURFP
        rts

; Drive CDRV's FAT read (if it is not yet): CURFP. It goes through DIRBUF.
getfat: bsr fatblk
        tst ,x
        bne .r
        pshs y
        bsr fatrd
.c:     lda ,x+
        sta ,y+
        decb
        bne .c
        ldx CURFP
        ldd #0100h              ; read, not changed
        std ,x
        puls y
.r:     rts

; Drive CDRV's FAT to its disk if it was changed (the rest of the sector as it is)
putfat: bsr fatblk
        tst 1,x
        beq .r
        pshs y
        bsr fatrd
.c:     lda ,y+
        sta ,x+
        decb
        bne .c
        lbsr wdir
        ldx CURFP
        clr 1,x
        puls y
.r:     rts

; The FAT sector to DIRBUF: X = the entries in it, Y = the ones at CURFP, B = NCLUS
fatrd:  bsr fatsec
        ldx #DIRBUF
        lda #0FFh
        sta DIRK
        lda #10
        lbsr dskio
        ldx #DIRBUF+5
        ldy CURFP
        leay 2,y
        ldb #NCLUS
        rts

; The FAT at CURFP was changed. Everything kept.
setfm:  pshs a,x
        ldx CURFP
        lda #1
        sta 1,x
        puls a,x,pc

; Cluster A's entry: X = its address, B = its value. A kept.
fatent: ldx CURFP
        leax 2,x
        tfr a,b
        abx
        ldb ,x
        rts

; The sectors used of cluster A: B
nsec:   bsr fatent
        cmpb #0C0h
        blo .f
        subb #0BFh
        rts
.f:     ldb #8
        rts

; A free cluster for the end of a file: A (its entry C0h). Disk Full.
alloc:  ldx CURFP
        leax 2,x
        clra
.l:     ldb ,x
        cmpb #0FFh
        beq .f
        leax 1,x
        inca
        cmpa #NCLUS
        blo .l
        ldb #67
        lbra error
.f:     ldb #0C0h
        stb ,x
        lbra setfm

; The clusters from A are freed
frchn:  ldb #NCLUS
        stb DCNT
.l:     cmpa #NCLUS
        bhs .r
        bsr fatent
        lda #0FFh
        sta ,x
        cmpb #0C0h
        bhs .r
        tfr b,a
        dec DCNT
        bne .l
.r:     lbra setfm

; The clusters of the chain from A: B
chlen:  clrb
.l:     incb
        pshs b
        bsr fatent
        tfr b,a
        puls b
        cmpa #NCLUS
        bhs .r
        cmpb #NCLUS
        blo .l
.r:     rts

; The sectors of the chain from A: D
fsecs:  clr DCNT
        clr DCNT+1
        ldb #NCLUS
        stb DT
.l:     bsr fatent
        cmpb #0C0h
        bhs .last
        ldx DCNT
        leax 8,x
        stx DCNT
        tfr b,a
        cmpa #NCLUS
        bhs .r
        dec DT
        bne .l
        bra .r
.last:  subb #0BFh
        clra
        addd DCNT
        std DCNT
.r:     ldd DCNT
        rts

; The free clusters: D
fcount: ldx CURFP
        leax 2,x
        clr DT
        lda #NCLUS
.l:     ldb ,x+
        cmpb #0FFh
        bne .n
        inc DT
.n:     deca
        bne .l
        clra
        ldb DT
        rts

; ---------------------------------------------------------------- directory
; Directory sector A of drive CDRV in DIRBUF
getdir: cmpa DIRK
        bne .rd
        ldb CDRV
        cmpb DIRD
        beq .r
.rd:    pshs a
        lda #0FFh
        sta DIRK
        lda ,s
        lbsr dsecad
        ldx #DIRBUF
        lda #10
        lbsr dskio
        puls a
        sta DIRK
        ldb CDRV
        stb DIRD
.r:     rts

; DIRBUF back to its sector
putdir: lda DIRK
        lbsr dsecad
wdir:   ldx #DIRBUF             ; (DIRBUF to the sector in DRCB)
        lda #9
        lbra dskio

; Entry B (0-231): X, its sector read
dent:   pshs b
        lsrb
        lsrb
        lsrb
        tfr b,a
        bsr getdir
        puls b
        andb #7
        lda #32
        mul
        ldx #DIRBUF
        leax d,x
        rts

; FNAME on drive CDRV: carry clear and DIDX = its entry, X = it; carry set if it is
; not there. FREEIX: the first free entry (FFh: none).
dfind:  lda #0FFh
        sta FREEIX
        clr DIDX
        clr DSEC
.s:     lda DSEC
        bsr getdir
        ldx #DIRBUF
.e:     lda ,x
        beq .fr
        cmpa #0FFh
        beq .end
        ldy #FNAME
        ldb #8
        pshs x
.c:     lda ,x+
        cmpa ,y+
        bne .ne
        decb
        bne .c
        puls x
        andcc #0FEh
        rts
.ne:    puls x
        bra .nx
.fr:    bsr .free
.nx:    leax 32,x
        inc DIDX
        cmpx #DIRBUF+256
        blo .e
        inc DSEC
        lda DSEC
        cmpa #NDIRS
        blo .s
        orcc #01h
        rts
.end:   bsr .free
        orcc #01h
        rts
.free:  lda FREEIX
        cmpa #0FFh
        bne .r
        lda DIDX
        sta FREEIX
.r:     rts

; ---------------------------------------------------------------- the files
; File B's FCB: U (0: none). B kept, X = its FMAP entry.
fcbof:  pshs b
        ldx #FMAP
        lslb
        abx
        ldu ,x
        puls b,pc

; File B (1-16) must be open on a disk: U = its FCB
dfcb:   tstb
        beq .bn
        cmpb #16
        bhi .bn
        ldx #FDEVT
        abx
        lda ,x
        beq .no
        bpl bmode
        bra fcbof
.bn:    ldb #50                 ; Bad File Number
        lbra error
.no:    ldb #57                 ; File Not Open
        lbra error
bmode:  ldb #51                 ; Bad File Mode
        lbra error

; CDRV from FCB U
setdrv: lda F_USE,u
        anda #03h
        sta CDRV
        rts

; Z clear if a file is open on drive CDRV
drvuse: ldy FCBP
        ldb NFCBV
        lda CDRV
        ora #80h
.l:     cmpa F_USE,y
        beq .y
        leay FCBSZ,y
        decb
        bne .l
        orcc #04h
        rts
.y:     andcc #0FBh
        rts

; Before an operation on drive CDRV: the directory is read again, and the FAT too
; if no file is open there (the disk may have been changed)
fresh:  lda #0FFh
        sta DIRK
        bsr drvuse
        bne .r
        lbsr fatblk
        clr ,x
        clr 1,x
.r:     rts

; Entry DIDX of CDRV may not be open: A = 0 by anybody, else for output
chkuse: sta DT
        ldy FCBP
        ldb NFCBV
.l:     lda CDRV
        ora #80h
        cmpa F_USE,y
        bne .n
        lda F_DIR,y
        cmpa DIDX
        bne .n
        tst DT
        beq .bad
        lda F_MOD,y
        cmpa #2
        beq .bad
.n:     leay FCBSZ,y
        decb
        bne .l
        rts
.bad:   ldb #52                 ; File Already Open
        lbra error

; FCB U's buffer to zeros
bclr:   leax F_BUF,u
        clrb
.l:     clr ,x+
        decb
        bne .l
        rts

; FCB U's sector to / from its buffer
ldsec:  lda #10
        bsr fcbio
        lda #1
        sta F_LD,u
        rts
wrsec:  lda #9
fcbio:  pshs a
        lda F_CL,u
        ldb F_SEC,u
        lbsr clsec
        leax F_BUF,u
        puls a
        lbra dskio

; DV_OPEN: file B, mode A (1 I, 2 O, 3 A, 4 R), FDRV, FNAME
dvopen: sta DMODE
        stb DFILE
        tst FNLEN
        lbeq bfd
.nm:    ldu FCBP                ; a free FCB
        ldb NFCBV
.f:     tst F_USE,u
        beq .got
        leau FCBSZ,u
        decb
        bne .f
        ldb #66                 ; Too Many Open Disk Files
        lbra error
.got:   stu DFCB
        leax ,u
        ldb #16
.z:     clr ,x+
        decb
        bne .z
        lda FDRV
        lbsr dsel
        lbsr dfind
        bcs .new
        lda DMODE
        cmpa #1
        lbeq .in
        cmpa #4
        lbeq .rnd
        clra                    ; O, A: nobody else may have it open
        lbsr chkuse
        lda DMODE
        cmpa #3
        lbeq .app
        ldb DIDX                ; O: the old one goes
        lbsr dent
        lda 14,x
        lbsr frchn
        bra .mk
.new:   lda DMODE
        cmpa #1
        lbeq fnf
.n2:    lda FREEIX
        cmpa #0FFh
        bne .n3
        ldb #65                 ; Directory Full
        lbra error
.n3:    sta DIDX
.mk:    lbsr alloc              ; a new file in entry DIDX, one cluster
        ldu DFCB
        sta F_FCL,u
        sta F_CL,u
        ldb DIDX
        lbsr dent
        ldy #FNAME
        ldb #8
.cn:    lda ,y+
        sta ,x+
        decb
        bne .cn
        ldb #24
.cz:    clr ,x+
        decb
        bne .cz
        leax -32,x
        lda DMODE
        cmpa #4
        bne .seq
        lda #1                  ; random: data, binary
        sta 11,x
        lda #0FFh
        sta 13,x
        bra .ent
.seq:   lda FTYPE
        sta 11,x
        lda FASCII
        sta 12,x
.ent:   lda 12,x
        sta F_ASC,u
        lda F_FCL,u
        sta 14,x
        lbsr putdir
        lbsr putfat
        lbsr bclr
        lda DMODE
        cmpa #4
        beq .r4
        lda #2
        lbra .done
.rnd:   ldb #4
        bra .ir
.in:    ldb #1
.ir:    pshs b                  ; I, R: others may read it too
        lda #1
        lbsr chkuse
        bsr .hd
        sta F_CL,u
        puls a
        bra .done
.r4:    lda #4
        bra .done
.hd:    ldb DIDX                ; its entry X: the type, ascii, the first cluster (A)
        lbsr dent
        ldu DFCB
        lda 11,x
        sta FTYPE
        lda 12,x
        sta FASCII
        sta F_ASC,u
        lda 14,x
        sta F_FCL,u
        rts
.app:   bsr .hd                 ; A: on from its end
        ldb #NCLUS
        stb DT
.w:     lbsr fatent
        cmpb #0C0h
        bhs .lst
        tfr b,a
        dec DT
        bne .w
        ldb #71                 ; Bad File Structure
        lbra error
.lst:   sta F_CL,u
        subb #0C0h
        andb #07h
        stb F_SEC,u
        lbsr ldsec
        leax F_BUF,u
        clrb
.f1:    lda ,x+
        cmpa #1Ah
        beq .fd
        incb
        bne .f1
        lda #1                  ; no end mark: the sector is full
        sta F_LD,u
        bra .a2
.fd:    stb F_POS,u
        clr F_LD,u
.a2:    lda #2
.done:  ldu DFCB
        sta F_MOD,u
        lda DIDX
        sta F_DIR,u
        lda CDRV
        ora #80h
        sta F_USE,u
        ldb DFILE
        ldx #FMAP
        lslb
        abx
        stu ,x
        rts

; DV_CLOSE: file B (an output file gets its end, the FAT is written)
dvclose:
        bsr funmap
        cmpa #2
        beq sclose
        cmpa #4
        lbeq putfat
        rts

; The end of output file U: 1Ah after ascii, the last sector, the FAT
sclose: tst F_ASC,u
        beq .b
        lda #1Ah
        bsr sputc
.b:     lbsr wrsec
        lbsr getfat
        lda F_CL,u
        lbsr fatent
        lda F_SEC,u
        adda #0C0h
        sta ,x
        lbsr setfm
        lbra putfat

; DV_DROP: file B is forgotten (after an error): FAT changes not written are lost
; if no other file is open on its drive
dvdrop: bsr funmap
        lbra fresh

; File B out of FMAP: U = its FCB, freed, CDRV its drive, A its mode; no file: back
; from the caller
funmap: lbsr fcbof
        clr ,x
        clr 1,x
        cmpu #0
        beq .no
        lbsr setdrv
        lda F_MOD,u
        clr F_USE,u
        rts
.no:    leas 2,s
        rts

; A byte to output FCB U
sputc:  tst F_LD,u
        beq .p
        pshs a
        bsr wrnext
        lbsr bclr
        puls a
.p:     leax F_BUF,u
        ldb F_POS,u
        abx
        sta ,x
        inc F_POS,u
        bne .r
        ldb #1
        stb F_LD,u
.r:     rts

; Output FCB U's full buffer is written: on to the next sector
wrnext: lbsr wrsec
        lbsr getfat
        clr F_LD,u
        clr F_POS,u
        ldd F_REC,u
        addd #1
        std F_REC,u
        lda F_SEC,u
        inca
        cmpa #8
        bhs .new
        sta F_SEC,u
        adda #0C0h
        bsr .en
        bra .m
.new:   lbsr alloc
        bsr .en
        sta F_CL,u
        clr F_SEC,u
.m:     lbra setfm
.en:    pshs a                  ; A to the entry of the buffer's cluster
        lda F_CL,u
        lbsr fatent
        puls a
        sta ,x
        rts

; Input FCB U's next byte without taking it: A, carry set at the end (and at an
; ascii file's 1Ah)
speek:  tst F_EOF,u
        bne .e
        tst F_LD,u
        bne .h
        lbsr ldsec
.h:     leax F_BUF,u
        ldb F_POS,u
        abx
        lda ,x
        tst F_ASC,u
        beq .ok
        cmpa #1Ah
        beq .e
.ok:    andcc #0FEh
        rts
.e:     orcc #01h
        rts

; ... and taking it
sgetc:  bsr speek
        bcs .r
        inc F_POS,u
        bne .ok
        pshs a
        bsr rdnext
        puls a
.ok:    andcc #0FEh
.r:     rts

; Input FCB U: on to the next sector
rdnext: clr F_LD,u
        clr F_POS,u
        ldd F_REC,u
        addd #1
        std F_REC,u
        lbsr getfat
        lda F_CL,u
        lbsr nsec
        inc F_SEC,u
        cmpb F_SEC,u
        bhi .r
        lbsr fatent
        cmpb #0C0h
        bhs .end
        cmpb #NCLUS
        bhs .end
        stb F_CL,u
        clr F_SEC,u
.r:     rts
.end:   lda #1
        sta F_EOF,u
        rts

; DV_GETC / DV_PEEK: file B's next byte (carry at the end). B, X kept.
dvgetc: pshs b,x,y,u
        bsr fmode1
        bsr sgetc
        puls b,x,y,u,pc
dvpeek: pshs b,x,y,u
        bsr fmode1
        lbsr speek
        puls b,x,y,u,pc

; File B must be open for input (fmode1) / in mode A (else Bad File Mode): U = its
; FCB, CDRV its drive
fmode1: lda #1
fmode:  pshs a
        lbsr fcbof
        lda F_MOD,u
        cmpa ,s+
        lbne bmode
        lbra setdrv

; DV_PUTC: A to file B. Everything kept.
dvputc: pshs d,x,y,u
        lda #2
        bsr fmode
        lda ,s
        lbsr sputc
        puls d,x,y,u,pc

; DV_EOF: A = FFh at file B's end
dveof:  lbsr fcbof
        lda F_MOD,u
        cmpa #1
        bne .no
        lbsr setdrv
        lbsr speek
        bcs .y
.no:    clra
        rts
.y:     lda #0FFh
        rts

; DV_LOF: file B's sectors (records)
dvlof:  lbsr fcbof
        lbsr setdrv
        lbsr getfat
        lda F_FCL,u
        lbra fsecs

; ---------------------------------------------------------------- random files
; GET / PUT [#]n[, record]: record (1-) of the random file n from / to its buffer.
; Without the record, the one after the last.
dvget:  clr DEXT
        bra rgp
dvput:  ldb #1
        stb DEXT
rgp:    lbsr chrgot
        cmpa #'#'
        bne .n
        lbsr chrget
.n:     lbsr frmbyt
        pshs b
        clra
        clrb
        std DT
        lbsr chrgot
        beq .go
        ldb #','
        lbsr synchr
        lbsr frmadr
        std DT
        beq .br
.go:    puls b
        lbsr dfcb
        lda F_MOD,u
        cmpa #4
        lbne bmode
        ldd DT
        bne .g
        ldd F_REC,u
        addd #1
.g:     pshs d
        lbsr setdrv
        lbsr getfat
        puls d
        bsr rloc
        bcs .past
        lda #10
        tst DEXT
        beq .io
        lda #9
.io:    lbsr fcbio
        lbsr putfat
        lbra nxtstt
.past:  lbsr bclr               ; past the end: zeros
        lbra nxtstt
.br:    ldb #70                 ; Bad Record Number
        lbra error

; Record D (1-) of random FCB U: F_CL, F_SEC (and F_REC). Past the end of the file:
; carry set, or the file grows if DEXT.
rloc:   std F_REC,u
        subd #1
        pshs b
        lsra
        rorb
        lsra
        rorb
        lsra
        rorb
        std DK                  ; clusters to go
        lda F_FCL,u
.w:     ldx DK
        beq .in
        leax -1,x
        stx DK
        lbsr fatent
        cmpb #0C0h
        blo .nx
        tst DEXT
        beq .past
        pshs x                  ; the last one is full and goes on
        lbsr alloc
        puls x
        sta ,x
        bra .w
.nx:    cmpb #NCLUS
        bhs .past
        tfr b,a
        bra .w
.in:    sta F_CL,u
        puls b
        andb #07h
        stb F_SEC,u
        lbsr fatent
        cmpb #0C0h
        blo .ok
        subb #0C0h
        cmpb F_SEC,u
        bhs .ok
        tst DEXT
        beq .p2
        ldb F_SEC,u
        addb #0C0h
        stb ,x
        lbsr setfm
.ok:    andcc #0FEh
        rts
.past:  puls b
.p2:    orcc #01h
        rts

; FIELD [#]n, width AS string variable[, ...]: the variables are the parts of file
; n's buffer (#0: the system buffer of DSKI$ / DSKO$)
dfield: cmpa #'#'
        bne .n
        lbsr chrget
.n:     lbsr frmbyt
        tstb
        bne .f
        ldx #SYSBUF
        bra .b
.f:     lbsr dfcb
        leax F_BUF,u
.b:     stx DVAR
        clr DK
        clr DK+1
.l:     lbsr chrgot
        beq .e
        ldb #','
        lbsr synchr
        lbsr frmbyt
        pshs b
        ldx #das
        lbsr kword
        lbsr ptrget
        lda VALTYP
        cmpa #3
        lbne tmerr
        puls b                  ; the width
        stb DT
        clra
        addd DK
        cmpd #256
        bhi .ov
        pshs d                  ; the next field's offset
        lda DT
        sta ,x
        ldd DVAR
        addd DK
        std 1,x
        puls d
        std DK
        bra .l
.e:     lbra nxtstt
.ov:    ldb #68                 ; Field Overflow
        lbra error
das:    fcc "AS"
        fcb 0

; The letters at X (0 at the end) must come next at TP
kword:  lbsr chrgot
.l:     lda ,x+
        beq .r
        ldy TP
        cmpa ,y+
        lbne snerr
        sty TP
        bra .l
.r:     rts

; DV_OPFOR: OPEN "file" FOR INPUT | OUTPUT | APPEND AS [#]n (TP at FOR, the name in
; FAC1's string): A = n, B = the mode (1 I, 2 O, 3 A)
dvopfor:
        lbsr getfn2
        lbsr chrget
        cmpa #TK_FUNC
        bne .out
        ldx TP
        lda 1,x
        cmpa #FN_INPUT
        lbne snerr
        leax 1,x
        stx TP
        lbsr chrget
        lda #1
        bra .as
.out:   cmpa #'A'
        beq .app
        ldx #wout
        bsr kword
        lda #2
        bra .as
.app:   ldx #wapp
        bsr kword
        lda #3
.as:    pshs a
        ldx #das
        bsr kword
        lbsr chrgot
        cmpa #'#'
        bne .n
        lbsr chrget
.n:     lbsr frmbyt
        tfr b,a
        puls b,pc
wout:   fcc "OUTPUT"
        fcb 0
wapp:   fcc "APPEND"
        fcb 0

; LSET / RSET variable = string: into the variable's field, to the left / right,
; spaces in the rest
dlset:  clr DRS
        bra lrset
drset:  ldb #1
        stb DRS
lrset:  lbsr ptrget
        lda VALTYP
        cmpa #3
        lbne tmerr
        stx DVAR
        ldb #TK_EQ
        lbsr synchr
        lbsr frmstr
        lbsr frestr             ; A = its length, X = its characters
        ldu DVAR
        ldy 1,u                 ; the field
        cmpy #BUFS
        blo .nf
        cmpy TXTTAB
        bhs .nf
        stx DK
        ldb ,u
        stb DT                  ; its width
        cmpa DT
        bls .k
        lda DT
.k:     sta DT+1                ; the characters that go in
        ldb DT
        subb DT+1               ; the spaces
        tst DRS
        beq .l
        bsr .pad
        bsr .cpy
        lbra nxtstt
.l:     bsr .cpy
        bsr .pad
        lbra nxtstt
.pad:   tstb
        beq .pr
        lda #' '
.p:     sta ,y+
        decb
        bne .p
.pr:    rts
.cpy:   lda DT+1
        beq .cr
        ldx DK
.c:     pshs b
        ldb ,x+
        stb ,y+
        puls b
        deca
        bne .c
.cr:    rts
.nf:    ldb #69                 ; String Not Fielded
        lbra error

; ---------------------------------------------------------------- statements
; KILL "file"
dvkill: lbsr getfnm
        lbsr endchk
        lbsr dnmchk
        ldd CURLIN              ; asked in direct mode
        cmpd #0FFFFh
        bne .go
        lbsr sure
        lbne nxtstt
.go:    lda FDRV
        lbsr dsel
        lbsr dfind
        lbcs fnf
        clra
        lbsr chkuse
        ldb DIDX
        lbsr dent
        clr ,x
        lda 14,x
        lbsr frchn
        lbsr putdir
        lbsr putfat
        lbra nxtstt

; NAME "old" AS "new" (on the same drive)
dname:  lbsr frmstr
        lbsr getfn2
        lda FDRV
        sta DRS
        ldx #FNAME
        ldu #DNAM
        lbsr cpy8
        ldx #das
        lbsr kword
        lbsr frmstr
        lbsr getfn2
        lbsr endchk
        bsr dnmchk
        cmpa DRS
        lbne bfd
        lbsr dsel
        lbsr dfind              ; the new name may not be there
        bcs .ok
        ldb #64                 ; File Already Exists
        lbra error
.ok:    ldx #FNAME              ; new <-> old
        ldu #DNAM
        ldb #8
.sw:    lda ,x
        pshs a
        lda ,u
        sta ,x+
        puls a
        sta ,u+
        decb
        bne .sw
        lbsr dfind
        lbcs fnf
        clra
        lbsr chkuse
        ldb DIDX
        lbsr dent
        tfr x,u
        ldx #DNAM
        bsr cpy8
        lbsr putdir
        lbra nxtstt

; The name just read is a disk's (else Device Unavailable) and not empty (else Bad
; File Descriptor): A = FDRV
dnmchk: lda FDRV
        bpl dunav
        tst FNLEN
        beq bfd
        rts
fnf:    ldb #63                 ; File Not Found
        fcb 8Ch                 ; (CMPX #: the LDB after it skipped)
bfd:    ldb #55                 ; Bad File Descriptor
        fcb 8Ch
dunav:  ldb #60                 ; Device Unavailable
        lbra error

; Drive A (FDRV) for the operation: CDRV; its directory and FAT afresh
dsel:   anda #03h
        sta CDRV
        lbsr fresh
        lbra getfat

; 8 bytes from X to U
cpy8:   ldb #8
.l:     lda ,x+
        sta ,u+
        decb
        bne .l
        rts

; "Are you sure(Y or N)?": Z set for Y
sure:   ldx #msure-1
        lbsr strout1
        lbsr keyin
        lbsr upcase
        pshs a
        lbsr outchr
        lbsr crdo
        puls a
        cmpa #'Y'
        rts
msure:  fcc "Are you sure(Y or N)?"
        fcb 0

; FILES (DV_FILES): drive FDRV's files: name, type, A / B, S / R, clusters
dvfiles:
        lda FDRV
        lbsr dsel
        clr DIDX
.l:     ldb DIDX
        cmpb #NDIRS*8
        bhs .end
        lbsr dent
        lda ,x
        cmpa #0FFh
        beq .end
        tsta
        beq .nx
        stx DVAR
        lbsr abortt
        ldb #8
        lbsr strout2
        bsr .sp
        ldx DVAR
        lda 11,x
        adda #'0'
        lbsr outchr
        bsr .sp
        ldx DVAR
        lda #'B'
        tst 12,x
        beq .b
        lda #'A'
.b:     lbsr outchr
        bsr .sp
        ldx DVAR
        lda #'S'
        tst 13,x
        beq .s
        lda #'R'
.s:     lbsr outchr
        bsr .sp
        ldx DVAR
        lda 14,x
        lbsr chlen
        clra
        lbsr outdec
        lbsr crdo
.nx:    inc DIDX
        bra .l
.end:   lbsr crdo
        lbsr fcount
        lbsr outdec
        ldx #mfree-1
        lbra strout1
.sp:    lda #' '
        lbra outchr
mfree:  fcc " Clusters Free"
        fcb 0Dh, 0

; Drive, track (0-39), sector (1-32: 17- the back) at TP -> CDRV, DRCB
dts:    bsr drvnum
        ldb #','
        lbsr synchr
        lbsr frmbyt
        cmpb #39
        lbhi fcerr
        stb DRCB+4
        ldb #','
        lbsr synchr
        lbsr frmbyt
        tstb
        lbeq fcerr
        cmpb #32
        lbhi fcerr
        clra
        cmpb #16
        bls .s
        subb #16
        inca
.s:     stb DRCB+5
        sta DRCB+6
        rts

; A drive number at TP: CDRV (Illegal Function Call past the drives)
drvnum: lbsr frmbyt
        cmpb MAXDRV
        lbhi fcerr
        stb CDRV
        rts

; After DSKO$ / DSKI$: the copies of the FAT and the directory may be old
dinval: lda #0FFh
        sta DIRK
        lbsr fatblk
        tst 1,x
        bne .r
        clr ,x
.r:     rts

; DSKO$ drive, track, sector: the system buffer to the sector
dsko:   bsr dts
        ldx #SYSBUF
        lda #9
        lbsr dskio
        bsr dinval
        lbra nxtstt

; DSKINI drive: the disk is initialized (formatted first if it never was)
dini:   bsr drvnum
        lbsr endchk
        lbsr drvuse
        beq .f
        ldb #59                 ; Device In Use
        lbra error
.f:     lbsr sure
        lbne nxtstt
        lda #0FFh
        sta DIRK
        lbsr fatblk
        clr ,x
        clr 1,x
        lbsr fatsec             ; is it formatted?
        lda #10
        sta DRCB
        ldx #DIRBUF
        stx DRCB+2
        lda CDRV
        sta DRCB+7
        ldx #DRCB
        jsr BDISK
        bcc .log
        cmpa #0Ah
        lbeq dmap
        lbsr pform
.log:   ldx #DIRBUF             ; the FAT: all free
        lda #0FFh
        bsr fill
        clr DIRBUF
        lbsr fatsec
        lbsr wdir
        ldx #DIRBUF             ; the directory: never used
        lda #0FFh
        bsr fill
        clr DSEC
.d:     lda DSEC
        lbsr dsecad
        lbsr wdir
        inc DSEC
        lda DSEC
        cmpa #NDIRS
        blo .d
        lda #0FFh
        sta DIRK
        lbra nxtstt

; 256 bytes A at X
fill:   clrb
.l:     sta ,x+
        decb
        bne .l
        rts

; Format drive CDRV: 40 cylinders, 2 sides, 16 sectors of 256 bytes; a boot sector
; that starts the ROM mode and an empty ID sector
pform:  lda #8
        sta DRCB
        lda CDRV
        sta DRCB+7
        ldx #DRCB
        jsr BRESTR
        lbcs dmap
        clr DFC
.cy:    lda DFC                 ; seek
        beq .s
        sta FDCDAT
        lda #1Bh
        sta FDCST
.w:     lda FDCREQ
        bita #40h
        beq .w
        ldx #HEADS
        ldb CDRV
        lda DFC
        sta b,x
.s:     clr DFH
.sd:    bsr wtrack
        inc DFH
        lda DFH
        cmpa #2
        blo .sd
        inc DFC
        lda DFC
        cmpa #40
        blo .cy
        ldx #DIRBUF
        clra
        bsr fill
        ldd #4F7Eh              ; CLRA, JMP 848Bh
        std DIRBUF
        ldd #848Bh
        std DIRBUF+2
        clr DRCB+4
        clr DRCB+6
        lda #1
        sta DRCB+5
        lbsr wdir
        clra
        clrb
        std DIRBUF
        std DIRBUF+2
        lda #3
        sta DRCB+5
        lbra wdir

; WRITE TRACK of cylinder DFC, side DFH
wtrack: pshs cc,u
        orcc #50h
        lda DFH
        sta FDCSIDE
        lda #1
        sta DFR
        lda #0F0h
        sta FDCST
        lda #4Eh
        ldy #32
        bsr wrun
.sec:   ldu #ftmpl
.r:     ldd ,u++
        tsta
        bne .run
        tstb
        beq .nx
        lda DFC
        cmpb #1
        beq .one
        lda DFH
        cmpb #2
        beq .one
        lda DFR
.one:   ldy #1
        bsr wrun
        bra .r
.run:   exg a,b
        pshs a
        clra
        tfr d,y
        puls a
        bsr wrun
        bra .r
.nx:    inc DFR
        lda DFR
        cmpa #17
        blo .sec
        lda #4Eh                ; to the end of the track
        ldy #0
        bsr wrun
        ldb FDCST
        puls cc,u
        bitb #40h
        beq .ok
        ldb #73                 ; Disk Write Protected
        lbra error
.ok:    rts

; Y bytes A to WRITE TRACK (it stops at INTRQ)
wrun:   ldb FDCREQ
        bmi .p
        bitb #40h
        beq wrun
        rts
.p:     sta FDCDAT
        leay -1,y
        bne wrun
        rts

; A sector: (count, byte) runs; count 0: byte 1 the cylinder, 2 the side, 3 the
; sector, 0 the end
ftmpl:  fcb 12, 00h, 3, 0F5h, 1, 0FEh, 0, 1, 0, 2, 0, 3, 1, 01h, 1, 0F7h
        fcb 22, 4Eh, 12, 00h, 3, 0F5h, 1, 0FBh, 128, 0E5h, 128, 0E5h
        fcb 1, 0F7h, 54, 4Eh, 0, 0

; ---------------------------------------------------------------- functions
; DSKF(drive): the free clusters
fdskf:  ldb #'('
        lbsr synchr
        lbsr drvnum
        ldb #')'
        lbsr synchr
        lbsr fresh
        lbsr getfat
        lbsr fcount
        lbra givd

; CVI / CVS / CVD(string): the number in its first 2 / 4 / 8 bytes
fcvi:   lbsr parn
        lbsr frestr
        cmpa #2
        lblo fcerr
        ldd ,x
        lbra givd
fcvs:   lda #4
        bra cvx
fcvd:   lda #8
cvx:    pshs a
        lbsr parn
        lbsr frestr
        cmpa ,s
        blo .fc
        puls a
        sta FAC1T
        lbra movfm
.fc:    lbra fcerr

; MKI$ / MKS$ / MKD$(number): its 2 / 4 / 8 bytes as a string
fmki:   lbsr parnum
        lbsr frcint
        std FBUF
        lda #2
        bra mkx
fmks:   lbsr parnum
        lbsr tosng
        ldx #FBUF
        lbsr movmf
        lda #4
        bra mkx
fmkd:   lbsr parnum
        lbsr todbl
        ldx #FBUF
        lbsr movmf
        lda #8
mkx:    ldx #FBUF
        lbra makstr

; LOC(n): random: the last record; sequential: the sectors done
floc:   lbsr parnum
        lbsr frcint
        tsta
        lbne fcerr
        lbsr dfcb
        ldd F_REC,u
        lbra givu

; DSKI$(drive, track, sector): the sector to the system buffer (FIELD #0); "" as
; its value
fdski:  ldb #'('
        lbsr synchr
        lbsr dts
        ldb #')'
        lbsr synchr
        ldx #SYSBUF
        lda #10
        lbsr dskio
        lbsr dinval
        clra
        ldx #SYSBUF
        lbra strtmp

dskres:                         ; the end of what stays
; ---------------------------------------------------------------- start
; Called by the cold start (DP = 0) once the screen is set, before the memory is
; laid out: the questions, then the buffers and TXTTAB after them. All of this
; section is used once, in the user's memory.
        org DSKLOAD
install:
        ldd #dvtab
        std DSKVEC
        lda #6
        sta DSKSTN
        ldd #dstw
        std DSKSTW
        ldd #dstj
        std DSKSTJ
        lda #9
        sta DSKFNN
        ldd #dfnw
        std DSKFNW
        ldd #dfnj
        std DSKFNJ
        lda #80h                ; "0:"
        sta DEFDEV
        sta DSKMOD
        ldx #DW
.c:     clr ,x+
        cmpx #DSKTOP
        blo .c
        lda #0FFh
        sta DIRK
        lbsr idsec              ; the system disk's settings
        jsr 86CFh
        ldx #mver-1
        lbsr strout1
        ldd IDBUF+24            ; both answers are on the disk: no questions
        beq .dr
        cmpa #4
        bhi .dr
        cmpb #15
        bhi .dr
        sta NDRVV
        deca
        bmi .dr
        sta MAXDRV
        bra .f1
.dr:    ldx #mdrv               ; drives: 1-4
        lbsr ask
        bcc .d1
        ldb #DEFDRV
.d1:    tstb
        beq .dr
        cmpb #4
        bhi .dr
        stb NDRVV
        decb
        stb MAXDRV
.fl:    ldx #mfil               ; files: 0-15
        lbsr ask
        bcc .f1
        ldb #DEFFIL
.f1:    cmpb #15
        bhi .fl
        stb MAXFN
        incb
        stb NFCBV               ; (and file 0)
        lbsr crdo
        ldx #FATS               ; the FATs, the FCBs, a 0, the text
        ldb NDRVV
.l1:    leax FATSZ,x
        decb
        bne .l1
        stx FCBP
        ldb NFCBV
.l2:    leax FCBSZ,x
        decb
        bne .l2
        leax 1,x
        stx TXTTAB
        ldx #BUFS
.c2:    clr ,x+
        cmpx TXTTAB
        blo .c2
        ldd #DSKBASE-1
        std MEMTOP
        std USRTOP
        rts

; The system disk's ID sector (drive 0, track 0, sector 3) to IDBUF: X = the PF keys
; (PFDEF's from byte 32 if byte 31 is "P", else DISK mode's), and AUTOUTY's
; program (bytes 16-23, nothing if the first is not a letter or a digit) to
; AUTORN; AUTOUTY's answers to the questions are bytes 24 (drives, 0: ask) and 25
; (files). The layout is this disk BASIC's: byte 0 "S" on a system disk.
idsec:  lda #10
        sta DRCB
        ldx #IDBUF
        stx DRCB+2
        ldd #0003h
        std DRCB+4
        clr DRCB+6
        clr DRCB+7
        ldx #DRCB
        jsr BDISK
        bcs .no
        lda IDBUF+16
        cmpa #'0'
        blo .pf
        cmpa #'z'
        bhi .pf
        ldx #IDBUF+16
        ldu #AUTORN
        ldb #8
.c:     lda ,x+
        sta ,u+
        decb
        bne .c
.pf:    ldx #IDBUF+32
        lda IDBUF+31
        cmpa #'P'
        beq .r
.no2:   ldx #pfdsk
.r:     rts
.no:    clr IDBUF+24            ; not read: ask
        bra .no2

; The question X (0 at its end) through the screen editor: B = the number typed,
; FFh if it is not one; carry set if nothing was typed (or BREAK)
ask:    ldu #LBUF
.c:     lda ,x+
        beq .e
        sta ,u+
        bra .c
.e:     lda #11h                ; (the colour, as INPUT's prompt)
        sta ,u+
        lda FORECOL
        sta ,u+
        tfr u,d
        subd #LBUF
        ldx #LBUF
        lbsr getln
        lbsr getdrop
        ldx #LBUF
.s:     lda ,x+
        cmpa #' '
        beq .s
        tsta
        beq .emp
        clrb
.d:     suba #'0'
        cmpa #9
        bhi .bad
        pshs a
        lda #10
        mul
        tsta
        puls a
        bne .bad
        pshs a
        addb ,s+
        bcs .bad
        lda ,x+
        beq .ok
        cmpa #' '
        bne .d
.ok:    andcc #0FEh
        rts
.bad:   ldb #0FFh
        andcc #0FEh
        rts
.emp:   orcc #01h
        rts
mver:   fcc "DISK VERSION"
        fcb 0Dh, 0
mdrv:   fcc "How many disk drives     ?"
        fcb 0
mfil:   fcc "How many disk files(0-15)?"
        fcb 0

; DISK mode's PF keys (the FM-7 manual's table), for 86CFh
pfdsk:  fcb 4
        fcc "AUTO"
        fcb 5
        fcc "LIST"
        fcb 0Dh
        fcb 4
        fcc "RUN"
        fcb 0Dh
        fcb 5
        fcc "CONT"
        fcb 0Dh
        fcb 6
        fcc "LLIST"
        fcb 0Dh
        fcb 5
        fcc "LOAD"
        fcb 22h
        fcb 5
        fcc "SAVE"
        fcb 22h
        fcb 5
        fcc "FILES"
        fcb 11
        fcc "SCREEN 7,7"
        fcb 0Dh
        fcb 6
        fcc "HARDC"
        fcb 0Dh

dskend:
        assert dskend <= DSKBASE, "the start code goes past DSKBASE"
NSYS    equ (dskres-DSKLOAD+255)/256    ; the system sectors of the disk
        assert NSYS <= 30, "the disk BASIC is more than the system sectors"

; ---------------------------------------------------------------- work
BUFS    equ TEXT                ; the buffers (the text of ROM mode is here)
SYSBUF  equ BUFS                ; FIELD #0, DSKI$, DSKO$
IDBUF   equ SYSBUF              ; the start: the ID sector
DIRBUF  equ SYSBUF+256
FATS    equ DIRBUF+256          ; the drives' FATs, then the FCBs
DW      equ dskres
DIRK    equ DW+2            ; the directory sector in DIRBUF (FFh: none)
DIRD    equ DW+3            ; its drive
CDRV    equ DW+4            ; the drive of the operation (0-3)
DRCB    equ DW+5            ; 8: the request block for the boot ROM
FMAP    equ DW+13           ; 34: files 0-16: their FCB (0: none)
DMODE   equ DW+47
DFILE   equ DW+48
DIDX    equ DW+49           ; a directory entry
DSEC    equ DW+50
FREEIX  equ DW+51
DEXT    equ DW+52
DK      equ DW+53           ; 2
DT      equ DW+55           ; 2
DVAR    equ DW+57           ; 2
DNAM    equ DW+59           ; 8
DCNT    equ DW+67           ; 2
DFC     equ DW+69           ; format: cylinder, side, sector
DFH     equ DW+70
DFR     equ DW+71
DRS     equ DW+72
DFCB    equ DW+73           ; 2
FCBP    equ DW+75           ; 2: the first FCB
NFCBV   equ DW+77           ; how many (the files asked + 1)
CURFP   equ DW+78           ; 2: drive CDRV's
NDRVV   equ DW+80           ; the drives asked
DSKTOP  equ DW+81
        assert DSKTOP <= 8000h, "the disk BASIC's work goes past 7FFFh"
