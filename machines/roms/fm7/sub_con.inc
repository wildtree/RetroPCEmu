; FM-7 sub system ROM: the console (included by subsys_c.asm).
;
; The screen is NC x NL characters (80/40 x 25/20); a character is 8 dots high in 25
; lines and 10 (8 and a gap of 2) in 20 lines, 8 dots wide in 80 columns and 16 in
; 40. The character and attribute buffers keep NC bytes a line (a width change
; that keeps the screen packs them again).
; Attribute: bits 2-0 colour, 3 reverse, 4 protected, 5 blank (erased, or a space
; that PUT wrote: a character byte other than a space is a NUL then. Programs put code
; in the character buffer, and it must not be read as text), 6 changed by the
; operator, 7 a field starts here. A field also ends where a line ends that the text did not
; run over from (LINK), so an unformatted screen is a field a logical line.
;
; Lines SL..SL+NS-1 scroll (scroll mode), the lines above and below are page mode 1
; and 2; with the PF keys shown the last two lines are theirs. Scrolling moves the
; whole picture with the VRAM offset and copies the lines outside the scroll area
; back, so graphics scroll with the text.

        org auto
; ---------------------------------------------------------------- addresses
; A = column, B = line -> X = the character's address (its attribute: CBSZ,x)
caddr:  pshs d
        lda NCOL
        mul
        addb ,s
        adca #0
        addd #CBUF
        tfr d,x
        puls d,pc

; A = the character of the cell at X (a blank one: a space or 0), Z as for A
        org auto
cellch: lda CBSZ,x
        anda #20h
        beq .c
        cmpa ,x                 ; (20h: the space)
        beq .s
        clra
        rts
.c:     lda ,x
.s:     tsta
        rts

; X = the cursor's character address
        org auto
curadr: pshs d
        bsr curd
        lbsr caddr
        puls d,pc
; D = the cursor's column, line
curd:   lda CX
        ldb CY
        rts

; A = column, B = line -> X = VRAM offset of the character's top dot line
        org auto
vadr:   pshs d
        tfr b,a
        lbsr vrow
        ldb ,s
        lda VCU+1               ; bytes a column: 1, or 2 at 40 columns
        mul
        leax d,x
        puls d,pc

; A = line -> X = VRAM offset of the line
        org auto
vrow:   pshs d
        ldb CHH
        mul
        lda #80
        mul
        tfr d,x
        puls d,pc

; D = column, line -> the next / previous cell in reading order
        org auto
cellnext:
        inca
        cmpa NCOL
        blo .r
        clra
        incb
.r:     rts
        org auto
cellprev:
        deca
        bpl .r
        lda NCOL
        deca
        decb
.r:     rts

        org auto
; ---------------------------------------------------------------- drawing
; Draw the character at column A, line B from the buffers.
drawcell:
        pshs d,x,u
        lbsr caddr
        lbsr cellch
        ldb CBSZ,x
        pshs d
        ldd 2,s
        lbsr vadr
        puls d
        lbsr cdsp
        puls d,x,u,pc

; Draw character A with attribute B at VRAM address X (CDSP); X = its font, U = the
; VRAM address.
        org auto
cdsp:   pshs d,x,y
        tst GRMON               ; green only: any colour is green, on black
        beq .c
        bitb #07h
        beq .c
        andb #0F8h
        orb #04h
.c:     stb DATR
        ldb #8
        mul
        addd #FONT
        std DFONT
        lda #1
        sta DPL
.plane: lda DATR                ; foreground in this plane: FF
        anda DPL
        beq .k1
        lda #0FFh
.k1:    sta DXM
        lda BCOL                ; background
        tst GRMON
        beq .bk
        clra
.bk:    anda DPL
        beq .k2
        lda #0FFh
.k2:    sta DBASE
        eora DXM
        sta DXM                 ; dots = DBASE ^ (glyph & DXM)
        lda DATR
        bita #08h
        beq .k3
        lda DXM                 ; reversed
        eora DBASE
        sta DBASE
.k3:    pshs x
        ldy DFONT
        clrb
        lda VCU+1
        deca
        bne .w40
.r80:   bsr .glyph
        anda DXM
        eora DBASE
        sta ,x
        leax 80,x
        incb
        cmpb CHH
        blo .r80
        bra .next
.w40:   bsr .glyph
        pshs d
        lsra
        lsra
        lsra
        lsra
        lbsr bitext
        tfr b,a
        anda DXM
        eora DBASE
        sta ,x
        lda ,s
        anda #0Fh
        lbsr bitext
        tfr b,a
        anda DXM
        eora DBASE
        sta 1,x
        puls d
        leax 80,x
        incb
        cmpb CHH
        blo .w40
.next:  puls x
        leax 4000h,x
        lsl DPL
        lda DPL
        cmpa #8
        lblo .plane
        puls d
        puls u
        puls y
        ldx DFONT
        rts
; font line B (0 past the glyph), Y the font
.glyph: clra
        cmpb #8
        bhs .gr
        lda b,y
.gr:    rts

        org auto
; Redraw the whole screen from the buffers.
redraw: pshs d
        clrb
.l:     cmpb NLIN
        bhs .r
        bsr drawrow
        incb
        bra .l
.r:     puls d,pc
; line B from the buffers
drawrow:
        clra
.c:     lbsr drawcell
        inca
        cmpa NCOL
        blo .c
        rts

        org auto
; The cursor: the bottom dot line of the cell, inverted.
curon:  pshs d
        tst CURON
        bne .r
        lda CFLG
        bita #01h
        beq .r
        lbsr curd
        std CURX
        lbsr curxor
        inc CURON
.r:     puls d,pc
        org auto
curoff: pshs d
        tst CURON
        beq .r
        ldd CURX
        lbsr curxor
        clr CURON
.r:     puls d,pc
        org auto
curxor: pshs d,x
        lbsr vadr
        ldd LINEB
        subd #80
        leax d,x
        com ,x
        com 4000h,x
        com -8000h,x
        lda VCU+1
        deca
        beq .r
        com 1,x
        com 4001h,x
        com -7FFFh,x
.r:     puls d,x,pc

        org auto
; ---------------------------------------------------------------- clearing
; Clear VRAM line X (one character line, all planes) to the background colour.
vclr:   pshs d,u
        ldd LINEB
        leau d,x
        lbsr vfill
        puls d,u,pc

        org auto
; Copy VRAM line X to line Y (all planes).
vcopy:  pshs d,x,y,u
        lda #3
        sta TMP+6
.p:     pshs x,y
        tfr x,u                 ; U up to X + LINEB to Y
        ldd LINEB
        leax d,x
        lbsr coplop
        puls x,y
        leax 4000h,x
        leay 4000h,y
        dec TMP+6
        bne .p
        puls d,x,y,u,pc

        org auto
; Clear line A: NULs, FILLA attributes, no link, background colour.
clrline:
        pshs x
        lbsr clrbuf
        lbsr vrow
        lbsr vclr
        puls x,pc
; the same in the buffers only
        org auto
clrbuf: pshs d,x
        ldx #LINK
        clr a,x
        tfr a,b
        clra
        lbsr caddr
        ldb NCOL
        lda FILLA
.c:     clr ,x+
        sta CBSZ-1,x
        decb
        bne .c
        puls d,x,pc

; Clear lines A..B.
        org auto
clrrows:
        pshs d
.l:     cmpa 1,s
        bhi .r
        lbsr clrline
        inca
        bra .l
.r:     puls d,pc

        org auto
; Everything: VRAM (at offset 0) and the buffers.
clsall: pshs d,x,u
        ldx #0
        ldu #4000h
        lbsr vfill
        lda #24                 ; the lines in use only
.l:     lbsr clrbuf
        deca
        bpl .l
        puls d,x,u,pc

        org auto
; A width change that keeps the screen: the buffers' lines from NCOL to A
; characters, the new columns cleared.
repack: pshs d,x,y,u
        cmpa NCOL
        beq .r
        sta TMP+4               ; the new width
        blo .dn
        lda #24                 ; wider: from the last line, each from its end
        sta TMP+5
.u1:    lda NCOL
        sta TMP+6
.u2:    dec TMP+6
        bsr .mv
        tst TMP+6
        bne .u2
        lda NCOL
        sta TMP+6
.u3:    bsr .dst
        clr ,u
        lda FILLA
        sta CBSZ,u
        inc TMP+6
        lda TMP+6
        cmpa TMP+4
        blo .u3
        dec TMP+5
        bpl .u1
        bra .r
.dn:    clr TMP+5               ; narrower: from the first line
.d1:    clr TMP+6
.d2:    bsr .mv
        inc TMP+6
        lda TMP+6
        cmpa TMP+4
        blo .d2
        inc TMP+5
        lda TMP+5
        cmpa #25
        blo .d1
.r:     puls d,x,y,u,pc
; line TMP+5, column TMP+6: the character and attribute to their new place
.mv:    ldb NCOL
        bsr .adr
        tfr d,x
        bsr .dst
        lda ,x
        sta ,u
        lda CBSZ,x
        sta CBSZ,u
        rts
.dst:   ldb TMP+4
        bsr .adr
        tfr d,u
        rts
; D = CBUF + line TMP+5 * B + column TMP+6
.adr:   lda TMP+5
        mul
        addb TMP+6
        adca #0
        addd #CBUF
        rts

        org auto
; ---------------------------------------------------------------- scrolling
; Scroll the scroll area up one line; its last line is cleared.
scroll: pshs d,x,y,u
        lda AREAT               ; the buffers
        ldb NCOL
        mul
        addd #CBUF
        tfr d,x
        ldb NCOL                ; U = the line below
        leau b,x
        lda AREAB
        suba AREAT
        mul
        tfr d,y
        beq .lk
.m:     lda ,u
        sta ,x
        lda CBSZ,u
        sta CBSZ,x
        leax 1,x
        leau 1,u
        leay -1,y
        bne .m
.lk:    ldx #LINK
        ldb AREAT
.l1:    cmpb AREAB
        bhs .sf
        incb
        lda b,x
        decb
        sta b,x
        incb
        bra .l1
.sf:    ldd SFCELL
        beq .sf2
        subb NCOL
        sbca #0
        std SFCELL
.sf2:   lda AREAB               ; the lines the area moves, twice
        suba AREAT
        lsla
        cmpa NLIN
        bhs .hw                 ; more than the lines outside it
        lda AREAT               ; else the area's lines up, the rest kept
.s1:    cmpa AREAB
        bhs .clr
        pshs a
        lbsr vrow
        tfr x,y
        inca
        lbsr vrow
        lbsr vcopy
        puls a
        inca
        bra .s1
.hw:    ldd VOFS                ; the whole picture up one line
        addd LINEB
        anda #3Fh
        andb #0E0h
        lbsr setvofs
;       the lines outside the area back down, from the last
        lda NLIN
.d1:    deca
        bmi .clr
        cmpa AREAB
        bhi .cp
        cmpa AREAT
        bhs .d1
.cp:    pshs a
        lbsr vrow               ; Y = the line, X = the one above it (above the
        tfr x,y                 ; first: the end of VRAM)
        tfr x,d
        subd LINEB
        anda #3Fh
        tfr d,x
        lbsr vcopy
        puls a
        bra .d1
.clr:   lda AREAB
        lbsr clrline
        puls d,x,y,u,pc

        org auto
; ---------------------------------------------------------------- the cursor's area
; The mode area of the cursor's line, and the fields other software reads.
setarea:
        lda CY
        cmpa LASTR
        bls .a1
        lda LASTR
        sta CY
.a1:    ldb SLIN
        stb TMP
        addb NSCR
        stb TMP+1               ; the line after the scroll area
        cmpa TMP
        bhs .a2
        clra                    ; page mode 1
        ldb TMP
        decb
        bra .set0
.a2:    cmpa TMP+1
        bhs .a3
        lda TMP                 ; scroll mode
        ldb TMP+1
        decb
        pshs d
        lda #1
        sta AREAS
        puls d
        bra .set
.a3:    lda TMP+1               ; page mode 2
        ldb LASTR
.set0:  clr AREAS
.set:   sta AREAT
        stb AREAB
setcad: pshs d,x
        ldd AREAT               ; .MDRG
        incb
        std MDRG
        lda #1
        tst AREAS
        bne .s
        inca
        ldb AREAT
        cmpb SLIN
        blo .s
        inca
.s:     sta MDRG+2
        lbsr curd
        lbsr vadr
        stx CVAD
        clra
        ldb AREAT
        lbsr caddr
        stx GTTOPC
        leax CBSZ,x
        stx GTTOPA
        lda NCOL
        deca
        ldb AREAB
        lbsr caddr
        stx GTBTMC
        leax CBSZ,x
        stx GTBTMA
        lbsr curadr
        stx CBAD
        leax CBSZ,x
        stx CAAD
        puls d,x,pc

        org auto
; Next line: at the end of a scroll area it scrolls, at the end of a page it goes
; to the top (after a bell and a key with the page limit on).
nextrow:
        lda CY
        cmpa AREAB
        bhs .bot
        inc CY
        rts
.bot:   tst AREAS
        lbne scroll
        lda CFLG
        bita #08h
        beq .top
        lda BEEP
        lbsr waitkey
.top:   lbra home_cy

; The cursor one cell on; past the line end the next line continues this one.
        org auto
advance:
        inc CX
        lda CX
        cmpa NCOL
        blo .r
        clr CX
        lbsr nextrow
        lda CY
        cmpa AREAT
        beq .r
        ldx #LINK
        ldb CY
        lda #LNKV
        sta b,x
.r:     rts

        org auto
; Write character B at the cursor and move on.
putch:  pshs d,x
        lbsr curadr
        stb ,x
        leax CBSZ,x
        lda CCOL
        anda #1Fh
        cmpb #' '
        bne .p0
        ora #20h
.p0:    cmpx SFCELL
        bne .p1
        ora #80h
        clr SFCELL
        clr SFCELL+1
.p1:    sta ,x
        lbsr curd
        lbsr drawcell
        lbsr advance
        puls d,x,pc

        org auto
; ---------------------------------------------------------------- fields
; Z set if line B continues the line before it
linked: pshs a,x
        ldx #LINK
        lda b,x
        cmpa #LNKV
        puls a,x,pc

; A = column, B = line -> A, B: the first cell of its field
        org auto
fstart: pshs x
.l:     lbsr caddr
        tst CBSZ,x
        bmi .r
        tsta
        bne .left
        lbsr linked
        bne .r
        tstb
        beq .r
        decb
        lda NCOL
.left:  deca
        bra .l
.r:     puls x,pc

; A = column, B = line -> A, B: the last cell of its field
        org auto
fend:   pshs x
.l:     pshs d
        inca
        cmpa NCOL
        blo .s
        incb
        cmpb LASTR
        bhi .stop
        lbsr linked
        bne .stop
        clra
.s:     lbsr caddr
        tst CBSZ,x
        bmi .stop
        leas 2,s
        bra .l
.stop:  puls d
        puls x,pc
; TMP = the last cell of the cursor's field; D = the cursor
fendcur:
        lbsr curd
        lbsr fend
        std TMP
        lbra curd

        org auto
; Z clear if column A is a tab stop
istab:  pshs d,x
        ldx #bit7
        tfr a,b
        andb #7
        lda b,x
        ldb ,s
        lsrb
        lsrb
        lsrb
        ldx #TABS
        anda b,x
        puls d,x,pc

        org auto
; ---------------------------------------------------------------- output and orders
; Output B bytes from X.
outstr: ldu #outch
; routine U for each of the B bytes from X (the byte in A and B; X ends past them)
eachb:  tstb
        beq .r
.l:     pshs b,x,u
        lda ,x
        tfr a,b
        jsr ,u
        puls b,x,u
        leax 1,x
        decb
        bne .l
.r:     rts

        org auto
; Output byte B: a character or (part of) an order.
outch:  lda OST
        bne .par
        lda CFLG
        bita #02h
        lbeq putch
        cmpb #7Fh
        beq .r
        cmpb #20h
        lbhs putch
        ldx #ordtab
        lslb
        jmp [b,x]
.r:     rts
.par:   clr OST
        deca
        lbeq o_sfp
        deca
        beq .sbx
        deca
        beq .sby
        deca
        beq .rcn
        deca
        beq .rcc
        lbra escseq
.sbx:   lda #3                  ; LOCATE's X, then its Y
        fcb 8Ch
.rcn:   lda #5                  ; the count, then the character
        std OST                 ; OPAR follows OST
        rts
.sby:   cmpb LASTR
        bhi .bad
        lda OPAR
        cmpa NCOL
        bhs .bad
        lbsr setcurd
        lbra setarea
.bad:   lda #3Dh
        sta SH_ERR
        rts
.rcc:   lda OPAR                ; the character, OPAR times
.rc1:   beq .r
        lbsr putch
        dec OPAR
        bra .rc1

        org auto
; ESC and character B
escseq: cmpb #23h
        bne .e1
        lda #1
        sta KLOCK
        rts
.e1:    cmpb #22h
        bne .e2
        clr KLOCK
        rts
.e2:    cmpb #39h
        bne .e3
        lda KEYW
        sta KEYR
        rts
.e3:    cmpb #67h
        bne .e4
        lda #1
        sta KEYMD
        rts
.e4:    cmpb #68h
        bne .eb
        clr KEYMD
        rts
.eb:    lda #3Eh
        sta SH_ERR
        rts

        org auto
ordtab: fdb o_nop, o_nop, o_nop, o_nop, o_nop, o_el,  o_nop, o_bel
        fdb o_bs,  o_ht,  o_lf,  o_home,o_ea,  o_cr,  o_nop, o_nop
        fdb o_nop, o_sf,  o_sba, o_rc,  o_nop, o_nop, o_nop, o_nop
        fdb o_nop, o_nop, o_nop, o_esc, o_rt,  o_lt,  o_up,  o_dn

        org auto
o_nop:  rts
        org auto
o_sf:   lda #1
        fcb 8Ch                 ; (CMPX #: over the next two bytes)
o_sba:  lda #2
        fcb 8Ch
o_rc:   lda #4
        fcb 8Ch
o_esc:  lda #6
        sta OST
        rts
        org auto
o_bel:  lda BEEP
        rts
        org auto
; GET's line feed, if it is still to come
lfdo:   tst LFPEND
        beq lfno
        clr LFPEND
o_lf:   lbsr nextrow
        ldx #LINK
        ldb CY
        clr b,x
lfno:   rts
        org auto
o_cr:   clr CX
        lda CFLG
        bita #20h
        lbne o_lf
        rts
        org auto
o_home: clr CX
home_cy:
        lda AREAT
        sta CY
        rts
        org auto
o_rt:   inc CX
        lda CX
        cmpa NCOL
        blo .r
        clr CX
.r:     rts
        org auto
o_lt:   dec CX
        bpl .r
        lda NCOL
        deca
        sta CX
.r:     rts
        org auto
o_up:   lda CY
        cmpa AREAT
        bls .w
        dec CY
        rts
.w:     lda AREAB
        sta CY
        rts
        org auto
o_dn:   lda CY
        cmpa AREAB
        bhs .w
        inc CY
        rts
.w:     lbra home_cy
        org auto
o_bs:   bsr bsok
        bcs .r
        lbsr curprev
        lbra setcurd
.r:     rts
; carry set if BS may not go back (a field starts here, or the area's top)
bsok:   lbsr curadr
        tst CBSZ,x
        bmi .no                  ; a field starts here
        lda CX
        bne .ok
        lda CY
        cmpa AREAT
        bls .no
.ok:    andcc #0FEh
        rts
.no:    orcc #01h
        rts
        org auto
o_ht:   ldu #putch
        bra tabloop
; spaces through routine U to the next tab stop
tabloop:
        lda CFLG
        bita #04h
        beq .r
.l:     ldb #' '
        pshs u
        jsr ,u
        puls u
        lda CX
        beq .r
        lbsr istab
        beq .l
.r:     rts
        org auto
o_ea:   ldd AREAT
        lbsr clrrows
        lbra o_home
; NULs from the cursor to the end of its field (B: the attribute bits to set)
        org auto
o_el:   ldb #20h
eraseto:
        stb TMP+2
        lbsr fendcur
.l:     pshs d
        lbsr caddr
        clr ,x
        lda CBSZ,x
        ora TMP+2
        sta CBSZ,x
        puls d
        lbsr drawcell
        cmpd TMP
        beq .r
        lbsr cellnext
        bra .l
.r:     rts
; SF: B = the attribute for what follows; the cursor's cell starts a field. The
; cell is not drawn: COLOR before LOCATE must not change the screen under the old
; cursor (blank the graphics there, or draw again a character the graphics hid:
; INOUE's map, printed as text and erased with LINE BF, came back in yellow).
        org auto
o_sfp:  lbsr curadr
        leax CBSZ,x
        stx SFCELL
        andb #1Fh
        stb CCOL
        lda ,x                  ; (an erased cell stays one)
        anda #20h
        ora #80h
        pshs a
        orb ,s+
        stb ,x
        rts

        org auto
; ---------------------------------------------------------------- console commands
; INIT 01: +3 BC, NC, NL, SL, NS, FD, ERS, GR
init:   ldx #SH_DAT
        lda ,x
        cmpa #7
        bhi .bad
        lda 1,x
        cmpa #80
        beq .nc
        cmpa #40
        bne .bad
.nc:    lda 2,x
        cmpa #25
        beq .nl
        cmpa #20
        bne .bad
.nl:    ldb 2,x                 ; the last console line
        decb
        tst 5,x
        beq .l1
        subb #2
.l1:    stb TMP+5
        lda 3,x                 ; SL
        cmpa TMP+5
        bhi .bad
        adda 4,x                ; SL + NS <= last + 1
        bcs .bad
        deca
        cmpa TMP+5
        bgt .bad
        ldb 6,x                 ; cleared, redrawn (another size) or kept
        bne .ers
        ldb #2
        ldy NCOL
        cmpy 1,x
        beq .ers
        clrb
.ers:   pshs b
        tstb
        bne .set
        lda 1,x                 ; kept in another width
        lbsr repack
.set:   ldd ,x
        std BCOL
        ldd 2,x
        std NLIN
        lda FDSP                ; the PF keys go off: their lines cleared
        pshs a
        ldd 4,x
        std NSCR
        lda 7,x
        sta GRMON
        puls a
        tsta
        beq .nf
        tst FDSP
        bne .nf
        lbsr clrpf
.nf:    puls b
        lbra conset
.bad:   lbsr condef
        lda #3Ch
        lbra cmderr

; the console as after reset: 80 x 25, all scrolling, cleared
        org auto
condef: ldd #0050h              ; BC 0, NC 80
        std BCOL
        ldd #1900h              ; NL 25, SL 0; NS 25, FD 0
        std NLIN
        std NSCR
        clr GRMON
        ldb #1
; set the console up from BCOL..GRMON; B: 0 redraw the text, 1 clear the screen,
; 2 leave the screen as it is
conset: pshs b
        lda #8
        ldb NLIN
        cmpb #25
        beq .c
        lda #10
.c:     sta CHH
        ldb #80
        mul
        std LINEB
        std VLU
        ldd NCOL                ; LNC, DNL as NCOL, NLIN
        std LNC
        ldb #1
        cmpa #80
        beq .vc
        incb
.vc:    clra
        std VCU
        lda NLIN
        deca
        tst FDSP
        beq .l
        suba #2
.l:     sta LASTR
        lbsr clrvofs
        clra
        clrb
        std SFCELL
        clr OST
        puls b
        tstb
        beq .keep
        cmpb #2
        beq .cx
        lbsr clsall
        clr CX                  ; the scroll area's first line
        lda NLIN+1
        sta CY
        bra .pf
.keep:  lbsr redraw
.cx:    lda CX
        cmpa NCOL
        blo .pf
        clr CX
.pf:    lbsr pfshow
        lbra setarea
; the VRAM offset cleared / set from D (the hardware registers too)
clrvofs:
        clra
        clrb
setvofs:
        std VOFS
        std VOFSH               ; VOFSL follows VOFSH
        rts

; The PF keys on the last line (the one above it blank), if shown.
        org auto
pfshow: tst FDSP
        beq .r
        pshs d,x,y,u
        bsr clrpf
        tfr a,b
        clra
        lbsr caddr
        ldy #PFTBL
        lda #8
        ldb VCU+1
        decb
        beq .w
        lda #4
.w:     sta TMP+4               ; columns a key
        lda #10
        sta TMP+5
.k:     ldb ,y
        stb TMP+6               ; characters left in its string
        leau 1,y
        lda TMP+4
        deca
        sta TMP+3
.c:     lda #' '
        tst TMP+6
        beq .sp
        lda ,u+
        dec TMP+6
.sp:    sta ,x
        lda #0Fh                ; reversed white
        sta CBSZ,x
        leax 1,x
        dec TMP+3
        bne .c
        leax 1,x
        leay 16,y
        dec TMP+5
        bne .k
        ldb NLIN
        decb
        lbsr drawrow
        puls d,x,y,u
.r:     rts
; the PF keys' two lines cleared; A = the last line
clrpf:  lda NLIN
        suba #2
        lbsr clrline
        inca
        lbra clrline

; ERASE 02: +3 W (0 all, 1 scroll area, 2 page 1, 3 page 2), +4 BC (W = 0)
; ERASE2 0D: the same, +5 attribute of the erased cells (0-15)
        org auto
erase:  lda #07h
        lbra erasew
        org auto
erase2: lda SH_DAT+2
        cmpa #15
        lbhi bad45
erasew: ora #20h
        sta FILLA
        lda SH_DAT
        bne .w1
        lda SH_DAT+1
        cmpa #7
        lbhi bad45
        sta BCOL
        lbsr clrvofs
        lbsr clsall
        lbsr pfshow
        lbsr home               ; the cursor to the scroll area's top, not the
        bra .done               ; screen's (CONSOLE 18,7:CLS, THE LOST WORLD)
.w1:    cmpa #1
        bne .w2
        lda NSCR
        beq .done
        lda SLIN
        tfr a,b
        addb NSCR
        decb
        bra .clr
.w2:    cmpa #2
        bne .w3
        lda SLIN
        beq .done
        tfr a,b
        decb
        clra
        bra .clr
.w3:    cmpa #3
        lbne bad45
        lda SLIN
        adda NSCR
        cmpa LASTR
        bhi .done
        ldb LASTR
.clr:   sta CY
        clr CX
        lbsr clrrows
.done:  lda #27h
        sta FILLA
        lbra setarea
        org auto
bad45:  lda #27h
        sta FILLA
        lda #45h
        lbra cmderr

; PUT 03: +1 S' (more follows in CONT), +3 N, +4 the string
        org auto
put:    ldx #SH_DAT
        ldb ,x+
        ldu #outch
; routine U for each of the B bytes from X; if S' is set, CONT goes on with it
eachgo: lbsr eachb
        lda SH_STAT
        bpl .end
        stu XFFN
        lda #1
        sta XFDIR
        rts
.end:   clr XFDIR
        cmpu #outch
        bne .r
        tst PAUSE               ; ESC pressed: wait for a key
        beq .r
        clr PAUSE
        lbsr waitkey
.r:     rts

; CNSCTL 0C: +3 the console control bits
        org auto
cnsctl: lda SH_DAT
        sta CFLG
        rts

; TABSET 0B: +3..+12 the tab stops
        org auto
tabset: ldx #SH_DAT
        ldu #TABS
        ldb #10
; B bytes from X to U
memcpy: tstb
        beq .r
.l:     lda ,x+
        sta ,u+
        decb
        bne .l
.r:     rts

; GBADR 0A: returns +3 X, +4 Y of the cursor
        org auto
gbadr:  lbsr curd
        std SH_DAT
        rts

        org auto
; ---------------------------------------------------------------- blocks
; Check the character box at SH_DAT (X1 Y1 X2 Y2): XST..XST+3, XST+4/5 the cell
cbox:   ldd SH_DAT
        std XST
        std XST+4
        ldd SH_DAT+2
        std XST+2
        lda XST+2
        cmpa NCOL
        bhs .bad
        cmpa XST
        blo .bad
        ldb XST+3
        cmpb NLIN
        bhs .bad
        cmpb XST+1
        blo .bad
        clr EDMOD
        clr XLV
        rts
.bad:   lda #3Dh
        lbra cmderr

; The box's next cell in A, B; carry set past its end.
        org auto
cnext:  lda XST+5
        cmpa XST+3
        bhi .end
        ldd XST+4
        pshs d
        inc XST+4
        lda XST+4
        cmpa XST+2
        bls .ok
        lda XST
        sta XST+4
        inc XST+5
.ok:    puls d
        andcc #0FEh
        rts
.end:   orcc #01h
        rts

; GCBLK1 06: +3 box; returns +1 S', +3 B, +4 the characters
        org auto
gcblk1: lbsr cbox
        ldx #gc1n
gcsend: stx XFFN
        ldx #SH_DAT+1
        ldb #124
        lbra sendout
        org auto
gc1n:   lbsr cnext
        bcs .r
        lbsr caddr
        lbsr cellch
        andcc #0FEh
.r:     rts

; GCBLK2 08: +3 box; returns +1 S', +3 B, +4 attribute, character, ...
        org auto
gcblk2: lbsr cbox
        ldx #gc2n
        lbra gcsend
        org auto
gc2n:   tst EDMOD
        bne .ch
        lbsr cnext
        bcs .r
        lbsr caddr
        stx GX1
        inc EDMOD
        lda CBSZ,x
        anda #0DFh
        andcc #0FEh
        rts
.ch:    clr EDMOD
        ldx GX1
        lbsr cellch
        andcc #0FEh
.r:     rts

; PCBLK1 07: +1 S', +3 box, +7 attribute, +8 B, +9 the characters
        org auto
pcblk1: lbsr cbox
        lda SH_DAT+4
        sta GCOL
        ldu #pcell
pcgo:   ldx #SH_DAT+6
        ldb SH_DAT+5
        lbra eachgo
; character A into the box's next cell, attribute GCOL
        org auto
pcell:  pshs a
        lbsr cnext
        bcs .r
        lbsr caddr
        pshs d
        lda 2,s
        sta ,x
        lda GCOL
        anda #0DFh
        sta CBSZ,x
        puls d
        lbsr drawcell
.r:     puls a,pc

; PCBLK2 09: +1 S', +3 box, +8 B, +9 attribute, character, ...
        org auto
pcblk2: lbsr cbox
        ldu #pc2b
        lbra pcgo
        org auto
pc2b:   tst EDMOD               ; an attribute, then its character
        bne .c
        sta GCOL
        inc EDMOD
        rts
.c:     clr EDMOD
        lbra pcell

; Send what XFFN gives (A, carry set at the end) to X (count at -1,X), at most B
; bytes; if there is more, S' is set and CONT gets the rest.
        org auto
sendout:
        stx SOPTR
        stb SOMAX
        clr SOCNT
.l:     lda SOCNT
        cmpa SOMAX
        bhs .full
        lbsr nextb
        bcs .end
        ldx SOPTR
        ldb SOCNT
        sta b,x
        inc SOCNT
        bra .l
.full:  lbsr nextb
        bcs .end
        sta XLA
        lda #1
        sta XLV
        lda #2
        sta XFDIR
        lda SH_STAT
        ora #80h
        bra .st
.end:   clr XFDIR
        lda SH_STAT
        anda #7Fh
.st:    sta SH_STAT
        ldx SOPTR
        lda SOCNT
        sta -1,x
        rts
        org auto
nextb:  tst XLV
        beq .call
        clr XLV
        lda XLA
        andcc #0FEh
        rts
.call:  jmp [XFFN]

        org auto
; ---------------------------------------------------------------- GET
; GET 04: +3 N, +4 the prompt (with orders); the operator edits the screen until
; RETURN (K 0), CTRL-C / CTRL-X (1) or CLS (2). Returns +3 K, +4 N, +5 12h X Y and
; the topmost changed field (N = 3: it is empty; N = 0: none).
get:    ldx #SH_DAT
        ldb ,x+
        lbsr outstr
        lbsr edit
        sta EKEY
        tsta
        lbne getnone
        lbsr curadr             ; RETURN: the cursor's field counts as changed
        lbsr markchg
        lda CX                  ; and the cursor goes below it, once the fields
        ldb CY                  ; are read (a one-line scroll area would lose them)
        lbsr fend
        stb CY
        clr CX
        inc LFPEND
; GETC 05: the next changed field, as GET
getc:   lda EKEY
        sta SH_DAT
        lbsr findmod
        lbcs getnone
        ldx #getn
        stx XFFN
        clr XLV
        ldx #SH_DAT+2
        ldb #123
        lbra sendout
; mark cell X changed by the operator
markchg:
        lda CBSZ,x
        ora #40h
        sta CBSZ,x
        rts
; the same for a cell whose character has been written: a NUL is an erased cell
chgcell:
        lda CBSZ,x
        anda #0DFh
        tst ,x
        bne .s
        ora #20h
.s:     ora #40h
        sta CBSZ,x
        rts
; the cell before the cursor
curprev:
        lbsr curd
        lbra cellprev
; the cursor's cell drawn
curdraw:
        lbsr curd
        lbra drawcell
; the cursor to A, B
setcurd:
        sta CX
        stb CY
        rts

        org auto
getnone:
        lda EKEY
        sta SH_DAT
        clr SH_DAT+1
        lda SH_STAT
        anda #7Fh
        sta SH_STAT
        rts

        org auto
; The topmost field with a changed cell: its M bits cleared; XST = its first
; cell, XST+4 the next to send, GX1 its last cell that is not NUL (GY1 = 0: all
; NUL). Carry set if there is none. The blank cells at the end count as spaces only
; if there is nothing but spaces in them, not a program's code with a 20h here and
; there (GY2; GX2, GY1+1 are GX1, GY1 without them).
findmod:
        clra
        clrb
.l:     cmpb LASTR
        bhi .none
        lbsr caddr
        pshs a
        lda CBSZ,x
        bita #40h
        puls a
        bne .got
        lbsr cellnext
        bra .l
.none:  orcc #01h
        rts
.got:   lbsr fstart
        std XST
        std XST+4
        lbsr fend
        std XST+2
        clra
        clrb
        std GY1
        sta GY2
        ldd XST
.c:     lbsr caddr
        pshs d
        lda CBSZ,x
        anda #0BFh
        sta CBSZ,x
        anda #20h
        beq .real
        lda ,x
        beq .nul
        cmpa #' '
        beq .sp
        sta GY2                 ; code
        ldd GX2
        std GX1
        lda GY1+1
        bra .st
.sp:    tst GY2
        bne .nul
        ldd ,s
        std GX1
        lda #1
.st:    sta GY1
        bra .nul
.real:  lda ,x
        beq .nul
        ldd ,s
        std GX1
        std GX2
        ldd #0101h
        std GY1
        clr GY2
.nul:   puls d
        cmpd XST+2
        beq .done
        lbsr cellnext
        bra .c
.done:  clr EDMOD
        andcc #0FEh
        rts

; GET's data: 12h, X, Y, then the field's characters (NULs inside as spaces)
        org auto
getn:   lda EDMOD
        cmpa #3
        bhs .ch
        inc EDMOD
        tsta
        bne .n1
        lda #12h
        bra .ok
.n1:    deca
        bne .n2
        lda XST
        bra .ok
.n2:    lda XST+1
        bra .ok
.ch:    tst GY1
        beq .end
        ldd XST+4
        cmpd GX1
        bne .more
        clr GY1
.more:  lbsr caddr
        lbsr cellnext
        std XST+4
        lbsr cellch
        bne .ok
        lda #' '
.ok:    andcc #0FEh
        rts
.end:   orcc #01h
        rts

        org auto
; The operator's editing; A = the end key (0 RETURN, 1 CTRL-C / CTRL-X, 2 CLS)
edit:   clr INSMD
        sta INSLED
.loop:  lbsr curon
        clr BLINK
.wk:    tst ABORT
        bne .abort
        lbsr keyget
        bcc .key
        lbsr idle
        bra .wk
.abort: lda #1
        bra .end
.key:   lbsr curoff
        cmpb #0Dh
        bne .k1
        clra
        bra .end
.k1:    cmpb #03h
        beq .cancel
        cmpb #18h
        bne .k2
.cancel:
        bra .abort
.k2:    cmpb #0Ch
        bne .k3
        lbsr o_ea
        lda #2
.end:   pshs a
        lbsr curoff
        clr INSMD
        sta INSLED
        puls a,pc
.k3:    pshs b                  ; the other keys
        ldx #edkeys
.kf:    lda ,x
        beq .type
        cmpa ,s
        beq .kgo
        leax 3,x
        bra .kf
.kgo:   puls b
        jsr [1,x]
        bra .tail
.type:  puls b
        cmpb #20h
        blo .loop
        lbsr typech
.tail:  lbsr setcad
        bra .loop

        org auto
edkeys: fcb 1Ch
        fdb o_rt
        fcb 1Dh
        fdb o_lt
        fcb 1Eh
        fdb o_up
        fcb 1Fh
        fdb o_dn
        fcb 0Bh
        fdb o_home
        fcb 12h
        fdb ed_ins
        fcb 7Fh
        fdb ed_del
        fcb 08h
        fdb ed_bs
        fcb 05h
        fdb ed_el
        fcb 09h
        fdb ed_tab
        fcb 11h
        fdb ed_dup
        fcb 06h
        fdb ed_nword
        fcb 02h
        fdb ed_pword
        fcb 1Ah
        fdb ed_nfield
        fcb 19h
        fdb ed_pfield
        fcb 0

        org auto
; Type B at the cursor (insert mode: the field's text moves right to a NUL).
typech: lbsr curadr
        lda CBSZ,x
        bita #10h
        beq .open
        lda BEEP                ; protected
        rts
.open:  tst INSMD
        beq .wr
        pshs b
        lbsr fendcur
.s:     pshs d
        lbsr caddr
        lbsr cellch
        puls d
        beq .found
        cmpd TMP
        beq .none
        lbsr cellnext
        bra .s
.none:  puls b
        lda BEEP
        rts
.found: std TMP+2               ; the NUL: cells move right into it
.sh:    ldd TMP+2
        cmpa CX
        bne .mv
        cmpb CY
        beq .ins
.mv:    pshs d
        lbsr caddr
        tfr x,y
        lbsr cellprev
        std TMP+2
        lbsr caddr
        lbsr cellch
        sta ,y
        tfr y,x
        lbsr chgcell
        puls d
        lbsr drawcell
        bra .sh
.ins:   puls b
.wr:    lbsr curadr
        stb ,x
        lda CBSZ,x
        anda #90h               ; the field start and protection stay
        ora #40h                ; changed
        pshs a
        lda CCOL
        anda #0Fh
        ora ,s+
        sta CBSZ,x
        lbsr curdraw
        lbra advance

        org auto
ed_ins: com INSMD
        beq .off
        lda INSLED
        rts
.off:   sta INSLED
        rts

        org auto
; DEL: the field's text from the cursor to a NUL moves left one
ed_del: lbsr fendcur
.l:     std TMP+2
        cmpd TMP
        beq .last
        lbsr cellnext
        pshs d
        lbsr caddr
        lbsr cellch             ; the next character comes here
        sta TMP+4
        ldd TMP+2
        lbsr caddr
        ldb TMP+4
        stb ,x
        lbsr chgcell
        ldd TMP+2
        lbsr drawcell
        puls d
        tst TMP+4
        bne .l                  ; up to a NUL
        rts
.last:  lbsr caddr
        clr ,x
        lbsr chgcell
        ldd TMP+2
        lbsr drawcell
        rts

; BS: back one (not over a field start) and delete
        org auto
ed_bs:  lbsr bsok
        bcs .r
        lbsr curprev
        lbsr setcurd
        lbra ed_del
.r:     rts

        org auto
ed_el:  ldb #60h
        lbra eraseto

        org auto
; TAB: spaces to the next tab stop
ed_tab: ldu #typech
        lbra tabloop

; DUP: the line above, from the cursor to the next tab stop
        org auto
ed_dup: lda CY
        cmpa AREAT
        bls .r
.l:     lbsr curd
        decb
        lbsr caddr
        lbsr cellch
        bne .t
        lda #' '
.t:     tfr a,b
        lbsr typech
        lda CX
        beq .r
        lbsr istab
        beq .l
.r:     rts

; the next / previous word (a run of characters other than space and NUL)
        org auto
ed_nword:
.in:    lbsr edch
        bls .out
        lbsr edfwd
        bcc .in
        rts
.out:   lbsr edch
        bhi .r
        lbsr edfwd
        bcc .out
.r:     rts
        org auto
ed_pword:
        lbsr edback
        bcs .r
.sp:    lbsr edch
        bhi .in
        lbsr edback
        bcc .sp
        rts
.in:    lbsr curprev
        cmpb AREAT
        blt .r
        lbsr caddr
        lbsr cellch
        cmpa #' '
        bls .r
        lbsr edback
        bcc .in
.r:     rts
; the character under the cursor compared with a space
        org auto
edch:   lbsr curadr
        lbsr cellch
        cmpa #' '
        rts
; the cursor forward / back in its area; carry set at the end
        org auto
edback: lbsr curprev
        cmpb AREAT
        lblt edend
        lbra edset
        org auto
edfwd:  lbsr curd
        lbsr cellnext
        cmpb AREAB
        lbhi edend
edset:  lbsr setcurd
        andcc #0FEh
        rts
        org auto
edend:  orcc #01h
        rts

        org auto
; the next field's start (from the end: the top of the area)
ed_nfield:
        lbsr curd
        lbsr fend
        lbsr cellnext
        cmpb AREAB
        bls .s
        clra
        ldb AREAT
.s:     lbra setcurd
; the previous field's start
        org auto
ed_pfield:
        lbsr curd
        lbsr fstart
        cmpa CX
        bne .s
        cmpb CY
        bne .s
        lbsr cellprev
        cmpb AREAT
        bge .f
        lda NCOL
        deca
        ldb AREAB
.f:     lbsr fstart
.s:     lbra setcurd

; Wait for a key (any but BREAK and the PF keys); it is taken.
        org auto
waitkey:
        pshs d
.w:     tst ABORT
        bne .r
        lbsr keyget
        bcc .r
        lbsr idle
        bra .w
.r:     puls d,pc
