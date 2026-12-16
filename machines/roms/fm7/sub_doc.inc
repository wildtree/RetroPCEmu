; FM-7 sub system ROM: routines at the addresses Fujitsu's ROM has them, for the
; software that calls them (included by subsys_c.asm). What each does and takes is
; from the sub system book's descriptions and its table of the ROM's routines.
;
; They run with DP = D0h, as the command loop leaves it. The buffers keep 80 bytes
; a line in 40 columns too, so addresses and positions worked out from them use 80
; where the book has the line's width. The buffer pointer (.BPY-.BVAD) is kept for
; these routines only; this ROM's PUT writes at the cursor.

; ---------------------------------------------------------------- the entries
        org 0E14Eh              ; INIT
        jmp init
        org 0E1CBh              ; DEFALT: the console as after reset
        jmp condef
        org 0E1DAh              ; HOME: the first area there is (scroll, page 1,
        jmp home                ; page 2); the cursor and buffer pointer at its top
        org 0E1F2h              ; CHGWIN: the same in the cursor's area
        jmp chgwin
        org 0E1FAh              ; BFPTRL: BUFPTR at column 0
        clr <BPX
        jmp bufptr              ; E1FC BUFPTR: .BPAD, .BAAD, .BVAD of .BPY, .BPX
        org 0E200h              ; BBADR: BADRN, kept in .BPAD, .BAAD
        jmp bbadr
        org 0E208h              ; BADRL: line A, column 0
        clrb
        fcb 8Ch                 ; (CMPX #: over the next two bytes)
        ldd <BPY                ; E20A BADRN: .BPY, .BPX
        jmp badr                ; E20C BADR: line A, column B -> X character, Y attribute
        org 0E21Ch              ; BVADR: BVADN, kept in .BVAD
        jmp bvadr
        org 0E221h              ; BVADL: line A, column 0
        clrb
        fcb 8Ch
        ldd <BPY                ; E223 BVADN: .BPY, .BPX
        jmp bvad                ; E225 BVAD: line A, column B -> D = VRAM address
        org 0E241h              ; NERASE (ERASE2)
        jmp erase2
        org 0E24Bh              ; ERASE
        jmp erase
        org 0E2D3h              ; ERSVRM: VRAM lines .CVTOP up to .CVTOP+1 (from the
        ldu #vline              ; top again past the last line)
        jmp cvrun
        org 0E2F4h              ; ERSS04: VRAM X up to U, to the background colour
        jmp vfill
        org 0E302h              ; (inside ERSVRM: the same)
        jmp vfill
        org 0E325h              ; ERSSOF: ERSSUB with the display off
        sta CRTON
        ldu #clrline            ; E328 ERSSUB: the lines in VRAM and the buffers
        jmp cvrund
        org 0E331h              ; ERSBUF: the lines in the buffers
        ldu #clrbuf
        jmp cvrun
        org 0E348h              ; ERSARA: X up to U filled with A
        jmp ersara
        org 0E368h              ; ERSV: VRAM X up to U cleared (A bit 0 = 0) or set;
        jmp ersv                ; A shifted right, X and U to the next plane
        org 0E388h              ; GAXCR: carry set if X, Y is on the screen
        jmp gaxcr
        org 0E392h              ; BAS: a byte's dots from the left
bit7:   fcb 80h,40h,20h,10h,08h,04h,02h,01h
        org 0E39Ah              ; GPGETR: A = the colour of dot X, Y
        jmp gpgetr
        org 0E3B7h              ; CFADR: X = character A's font
        jmp cfadr
        org 0E3C3h              ; CBADR: the cursor's addresses: X character, Y
        jmp cbadr               ; attribute, D VRAM (.CBAD, .CAAD, .CVAD)
        org 0E3D5h              ; CAXCR: carry set if column A, line B is on the console
        jmp caxcr
        org 0E3DCh              ; GADDR: X, Y -> U = blue VRAM byte, B = the dot's bit
        jmp gaddr
        org 0E3F2h              ; GXOFF: X = D / 8, B = D mod 8
        tfr d,x
        jmp gxoffr              ; E3F4 GXOFFR: X = D / 8, B = X mod 8
        org 0E3FBh              ; LSRD3: D / 8
lsrd3:  lsra
        rorb
        lsra
        rorb
        lsra
        rorb
        rts
        org 0E442h              ; GAXCHK: error 41h if X, Y is off the screen
        jmp gaxchk
        org 0E4C1h              ; GPOR: the dots B set in VRAM byte U
        orb ,u
        stb ,u
        rts
        org 0E4CCh              ; GPNOP
        rts
        andb ,u                 ; E4CD GPAND
        stb ,u
        rts
        org 0E4DAh              ; GPEOR
        eorb ,u
        stb ,u
        rts
        org 0E518h              ; CDSPC: character A, attribute B at the cursor
        ldx <CVAD
        fcb 8Ch
        ldx <BVAD               ; E51B CDSPB: at the buffer pointer
        jmp cdsp                ; E51D CDSP: at VRAM address X
        org 0E5E0h              ; GET
        fcb 8Ch
        bra $+5                 ; E5E1 PUT
        jmp get
        jmp put
        org 0E676h              ; PUTSPC: a space at the buffer pointer
        lda #' '
        jmp putchr              ; E678 PUTCHR: character A there; the pointer on
        org 0E6A0h              ; PUTOEL: NULs to the field's end
        ldu #o_el
        jmp bpdo
        org 0E6A8h              ; GETBEL, PUTOBL: the bell
        tst BEEP
        rts                     ; E6AB PUTNOP
        ldu #o_ea               ; E6AC PUTOCL: the area cleared
        jmp bpdo
        org 0E6B4h              ; PUTOCR
        ldu #o_cr
        jmp bpdo
        org 0E6BEh              ; PUTOLF
        ldu #o_lf
        jmp bpdo
        org 0E6C6h              ; PUTOHM
        ldu #o_home
        jmp bpdo
        org 0E76Bh              ; PUTOBS
        ldu #o_bs
        jmp bpdo
        org 0E77Eh              ; BTOC: the buffer pointer's work area to the cursor's
        jmp btoc
        org 0E787h              ; CTOB: the cursor's to the buffer pointer's
        jmp ctob
        org 0E793h              ; PUTOTB
        ldu #o_ht
        jmp bpdo
        org 0E79Dh              ; TABCHK: Z clear if column A is a tab stop
        jmp istab
        org 0E7BAh              ; PUTINC: the buffer pointer on one
        ldu #advance
        jmp bpdo
        org 0E7DEh              ; PUTDW: down a line
        ldu #nextrow
        jmp bpdo
        org 0E82Eh              ; SCROLL: the scroll area up a line
        jmp scroll
        org 0E8F1h              ; COPLOP: U up to X copied to Y
        jmp coplop
        org 0E975h              ; GETRNG: GTTOPC-GTBTMA of the cursor's area
        jmp setcad
        org 0E989h              ; GETNOP
        rts
        org 0EA14h              ; CSRL: the cursor right (column 0 after the last)
        jmp o_rt
        org 0EA1Fh              ; CSLL: left
        jmp o_lt
        org 0EA29h              ; CSUL: up (the area's last line after its first)
        jmp o_up
        org 0EA37h              ; CSDL: down
        jmp o_dn
        org 0EA44h              ; CSR: on one; carry set past the area's end
        jmp csr
        org 0EA60h              ; CSL: back one; carry set before its start
        jmp csl
        org 0EA79h              ; GETENC: the cursor to character address X
        leay CBSZ,x
        bra $+2
        jmp getena              ; EA7F GETENA: to attribute address Y
        org 0EA83h              ; GETEN: to D cells from the area's first line
        jmp geten
        org 0EA94h              ; CSHOME: the area's top
        jmp o_home
        org 0EA97h              ; CSHOM0: the field start from attribute address Y on
        jmp cshom0
        org 0EAB0h              ; GETFFD: the next field
        jmp ed_nfield
        org 0EAB8h              ; GETBFD: the previous field
        jmp ed_pfield
        org 0EABEh              ; GETBHM: the field start at or before address Y
        jmp getbhm
        org 0EAE0h              ; INSERT: insert mode on / off
        jmp insert
        org 0EAECh              ; ELKEY: NULs to the field's end, as changed
        jmp ed_el
        org 0EB21h              ; GETDUP
        jmp ed_dup
        org 0EB2Bh              ; TAB
        clra
        jmp tabdup              ; EB2C TABDUP: A = 0 TAB, else DUP
        org 0EB56h              ; CSRW: the next word
        jmp ed_nword
        org 0EBA4h              ; CSLW: the previous word
        jmp ed_pword
        org 0EBDCh              ; GETBS
        jmp ed_bs
        org 0EBE8h              ; GETDEL
        jmp ed_del
        org 0EC46h              ; GETC
        jmp getc
        org 0ECECh              ; GETBAD
        jmp gbadr
        org 0ECF4h              ; CGBLK2
        fcb 8Ch
        bra $+5                 ; ECF5 CGBLK1
        jmp gcblk2
        jmp gcblk1
        org 0ED71h              ; CPBLK2
        fcb 8Ch
        bra $+5                 ; ED72 CPBLK1
        jmp pcblk2
        jmp pcblk1
        org 0EDBCh              ; TABSET
        jmp tabset
        org 0EDC8h              ; CNSCTL
        jmp cnsctl
        org 0EDD3h              ; CURON: the cursor shown, blinking
        lda <CFLG
        ora #01h
        sta <CFLG
        clr <CURSR
        rts
        org 0EDE8h              ; CURSET: the cursor to the buffer pointer, stopped
        jsr btoc
        bra curstp
        bsr curstp              ; EDED CURSCL: stopped and cleared
        jmp curoff              ; EDEF CURCLR: cleared
        org 0EE01h
curstp: lda #80h                ; CURSTP: the blink stopped
        bra curst1
        org 0EE07h              ; CURGO: it blinks again
        clra
curst1: sta <CURSR
        rts
        org 0EE0Eh              ; INDICT: the PF keys, if shown
        jmp pfshow
        org 0EE43h              ; INDSPC: a space at VRAM U
        clra
        clrb
        jmp indchr              ; EE45 INDCHR: character A, colour B at VRAM U; U on
        org 0EE72h              ; CHRLN
        jmp cline
        org 0EE98h              ; LINE
        jmp line
        org 0F092h              ; LNAND: VRAM U up to U+B cleared
        clra
        fcb 8Ch
        lda #0FFh               ; F094 LNOR: set
        jmp lnfill
        org 0F0A2h              ; LNNOP
        rts
        jmp lneor               ; F0A3 LNEOR: inverted
        org 0F0C4h              ; CHAIN
        jmp chain
        org 0F103h              ; SYMBOL
        jmp symbol
        org 0F21Bh              ; CHANGE
        jmp ccolor
        org 0F286h              ; GBLK1
        jmp ggblk1
        org 0F3B6h              ; GBLK2
        jmp ggblk2
        org 0F412h              ; POINT
        jmp point
        org 0F446h              ; PBLK1
        jmp pgblk1
        org 0F589h              ; PBLK2
        jmp pgblk2
        org 0F631h              ; LNXOR: VRAM X up to X+B ORed with RAM Y
        jmp lnxor
        org 0F647h              ; LNXAND: ANDed with RAM Y inverted
        jmp lnxand
        org 0F657h              ; LNXNOP
        rts
        org 0F65Eh              ; LNXEOR: XORed with RAM Y
        jmp lnxeor
        org 0F67Dh              ; GCURS
        jmp gcurs
        org 0FA8Ah              ; PAINT
        jmp paint
        org 0FD5Ch              ; INKEY
        jmp inkey
        org 0FD95h              ; INCKBX: X past the key buffer -> its start
        cmpx #0D380h
        blo $+5
        ldx #KEYBUF
        rts
        org 0FDE6h              ; KSTBUF: key B into the buffer
        jmp keyput
        org 0FE02h              ; FUNKEY
        jmp defpf
        org 0FE34h              ; CLRARA: B bytes (0: 256) from X cleared
        pshs x
clrar1: clr ,x+
        decb
        bne clrar1
        puls x,pc
        jmp funadr              ; FE3D FUNADR: X = PF key B's definition
        org 0FE46h              ; GSTRPF
        jmp getpf
        org 0FE7Ch              ; SETTIM
        jmp setime
        org 0FEA4h              ; REDTIM
        jmp getime
        org 0FF6Fh              ; TEST
        jmp test

; ---------------------------------------------------------------- the buffer pointer
        org auto
home:   clra
        tst NSCR
        beq .s
        lda SLIN
.s:     sta CY
chgwin: lbsr setarea
        lbsr o_home
        lbra ctobs

        org auto
bufptr: lbsr bbadr
bvadr:  ldd BPY
        lbsr bvad
        std BVAD
        rts
        org auto
bbadr:  ldd BPY
        lbsr badr
        stx BPAD
        sty BAAD
        rts
; line A, column B -> X = the character's address, Y = its attribute's
        org auto
badr:   exg a,b
        lbsr caddr
        leay CBSZ,x
        exg a,b
        rts
; line A, column B -> D = the VRAM address
        org auto
bvad:   pshs x
        exg a,b
        lbsr vadr
        tfr x,d
        puls x,pc

; routine U at the buffer pointer, which then follows the cursor
        org auto
bpdo:   lbsr btoca
        jsr ,u
ctobs:  lbsr setcad
ctob:   pshs d,x,y
        ldx #CY
        ldy #BPY
        lbra cp8
        org auto
btoc:   pshs d,x,y
        ldx #BPY
        ldy #CY
cp8:    lda #8
.l:     ldb ,x+
        stb ,y+
        deca
        bne .l
        puls d,x,y,pc
        org auto
btoca:  lbsr btoc
        lbra setarea
        org auto
putchr: tfr a,b
        lbsr btoca
        lbsr putch
        lbra ctobs

        org auto
; ---------------------------------------------------------------- the cursor
cbadr:  lda CY
        ldb CX
        lbsr badr
        stx CBAD
        sty CAAD
        lbsr bvad
        std CVAD
        rts
        org auto
csr:    lbsr edfwd              ; past the area's end: its top
        bcc .r
        clr CX
        lda AREAT
        lbra csl1
.r:     rts
        org auto
csl:    lbsr edback             ; before its start: its end
        bcc csret
        lda NCOL
        deca
        sta CX
        lda AREAB
csl1:   sta CY
        orcc #01h
csret:  rts

        org auto
getena: tfr y,d
        subd GTTOPA
        lbcs gnr
geten:  pshs d,x
        ldx #-1
.d:     leax 1,x
        subd #80
        bhs .d
        addd #80
        stb CX
        tfr x,d
        addb AREAT
        stb CY
        puls d,x,pc
        org auto
cshom0: bsr fldpre
        lbra ed_nfield
getbhm: bsr fldpre
        lbra ed_pfield
; the cursor to attribute address Y, unless a field starts there: then
; straight back to the caller
fldpre: lbsr getena
        lbsr curadr
        tst CBSZ,x
        bmi .r
        rts
.r:     leas 2,s
        rts
        org auto
gnr:    rts

        org auto
insert: pshs a
        lbsr ed_ins
        puls a,pc
        org auto
tabdup: tsta
        lbeq ed_tab
        lbra ed_dup

; character A, colour B at VRAM U; U to the next character
        org auto
indchr: pshs d,x
        tfr u,x
        lbsr cdsp
        ldd VCU
        leau d,u
        puls d,x,pc

        org auto
; ---------------------------------------------------------------- checks and addresses
caxcr:  cmpa NCOL
        bhs .no
        cmpb LASTR
        bhi .no
        orcc #01h
        rts
.no:    andcc #0FEh
        rts
        org auto
gaxcr:  cmpx #640
        bhs .no
        cmpy #200
        bhs .no
        orcc #01h
        rts
.no:    andcc #0FEh
        rts
        org auto
gaxchk: lbsr gaxcr
        lbcc err41
        rts
        org auto
gpgetr: stx GX1
        sty GY1
        lbra pixcol
        org auto
cfadr:  pshs d
        ldb #8
        mul
        addd #FONT
        tfr d,x
        puls d,pc
        org auto
gaddr:  pshs a,x
        tfr y,d
        lda #80
        mul
        pshs d
        tfr x,d
        lbsr lsrd3
        addd ,s++
        tfr d,u
        ldb 2,s
        andb #7
        ldx #bit7
        ldb b,x
        puls a,x,pc
        org auto
gxoffr: exg d,x
        andb #7
        pshs b
        tfr x,d
        lbsr lsrd3
        tfr d,x
        puls b,pc
        org auto
funadr: pshs a
        lda #16
        mul
        addd #PFTBL-16
        tfr d,x
        puls a,pc

        org auto
; ---------------------------------------------------------------- erasing
; routine U for each line from .CVTOP up to .CVTOP+1, from the top again past the
; last line
cvrun:  ldd CVTOP
        cmpb NLIN
        bls .one
        subb NLIN
        pshs b
        ldb NLIN
        bsr .one
        clra
        puls b
.one:   pshs b
.l:     cmpa ,s
        bhs .r
        jsr ,u
        inca
        bra .l
.r:     puls b,pc
        org auto
cvrund: lbsr cvrun
        lda CRTON               ; the display on (ERSSOF)
        rts
        org auto
vline:  pshs x
        lbsr vrow
        lbsr vclr
        puls x,pc

        org auto
; X up to U filled with A
ersara: pshs d,y,u
        pshs x
        tfr u,d
        subd ,s++               ; the bytes
        bls .r
        lsra
        rorb
        tfr d,y                 ; the words; C, an odd byte
        lda ,s
        bcc .e
        sta ,x+
.e:     tfr a,b
        leay ,y
        beq .r
.w:     std ,x++
        leay -1,y
        bne .w
.r:     puls d,y,u,pc
        org auto
ersv:   lsra
        pshs a,x,u
        lda #0                  ; carry to 00h / 0FFh (LDA keeps the carry)
        sbca #0
        lbsr ersara
        puls a,x,u
        leax 4000h,x
        leau 4000h,u
        rts

; VRAM X up to U (0-4000h, the VRAM offset is the hardware's) erased to the
; background colour in each plane
        org auto
vfill:  pshs a,x,u
        lda BCOL
        lbsr ersv
        lbsr ersv
        lbsr ersv
        puls a,x,u,pc

        org auto
; U up to X copied to Y
coplop: pshs x
.l:     cmpu ,s
        bhs .r
        ldd ,u++
        std ,y++
        bra .l
.r:     puls x,pc

        org auto
; ---------------------------------------------------------------- VRAM bytes
; U up to U+B filled with A / inverted
lnfill: incb
.l:     sta ,u+
        decb
        bne .l
        rts
        org auto
lneor:  incb
.l:     com ,u+
        decb
        bne .l
        rts
; X up to X+B with Y: ORed, ANDed with it inverted, XORed
        org auto
lnxor:  incb
.l:     lda ,y+
        ora ,x
        sta ,x+
        decb
        bne .l
        rts
        org auto
lnxand: incb
.l:     lda ,y+
        coma
        anda ,x
        sta ,x+
        decb
        bne .l
        rts
        org auto
lnxeor: incb
.l:     lda ,y+
        eora ,x
        sta ,x+
        decb
        bne .l
        rts
