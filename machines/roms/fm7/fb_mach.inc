; F-BASIC: the machine's statements (screen, graphics, sound) and the cassette files
; (included by fbasic30.asm).
;
; Cassette files (CAS0:): a leader of FFh bytes, then blocks of 01h 3Ch, the type
; (00h header, 01h data, FFh end), the length, the data and a checksum (the sum of
; the type, the length and the data). The header holds the name (8), the file type
; (0 BASIC, 1 data, 2 machine code) and the ascii flag (FFh), then zeros (20
; bytes). A BASIC program in binary is FFh (FEh: protected), the UNLIST line (FFFFh:
; none) and the text as it is in memory; machine code is 00h, the length, the
; address and the bytes, then FFh 00h 00h and the start address. One file can be
; open at a time.

RFLAG   equ 0FEh            ; LOAD ..., R: run it
KSC     equ 0B6h            ; CIRCLE: (FNPAR) 2 bytes

; ---------------------------------------------------------------- arguments
        org auto
; "(" x "," y ")" -> GX, GY
getxy:  ldb #'('
        lbsr synchr
        lbsr frmint
        std GX
        ldb #','
        lbsr synchr
        lbsr frmint
        std GY
        ldb #')'
        lbra synchr

; The first of the optional parameters: carry set if it is left out (at "," or
; the end), else D = its value
arg1:   lbsr chrgot
        beq argno
        cmpa #','
        beq argno
        lbsr frmint
        andcc #0FEh
        rts
argno:  orcc #01h
        rts

; "," and an optional parameter: carry set if it is left out, else D
nxtarg: lbsr chrgot
        beq argno
        cmpa #','
        lbne snerr
        lbsr chrget
        beq argno
        cmpa #','
        beq argno
        lbsr frmint
        andcc #0FEh
        rts

; "," and an optional function (PSET, PRESET, OR, AND, XOR, NOT, or its code as
; a number): carry set if it is left out, else B = its code
fnarg:  lbsr chrgot
        beq argno
        cmpa #','
        lbne snerr
        lbsr chrget
        beq argno
        cmpa #','
        beq argno
        ldx #fnwtab
        clrb
.l:     cmpa b,x
        beq .w
        incb
        cmpb #6
        blo .l
        lbsr frmint
        andcc #0FEh
        rts
.w:     lbsr chrget             ; (B kept)
        andcc #0FEh
        rts
fnwtab: fcb 0A6h, 0A7h, TK_OR, TK_AND, TK_XOR, TK_NOT ; PSET PRESET OR AND XOR NOT

; Send the command at LBUF (B bytes) and wait for it (A = the error)
gcmd:   bsr gcmdn
        lbra subrcv
; ... and go on while the sub system draws (the next command waits for it)
gcmdn:  lbsr outfl
        clr LBUF
        clr LBUF+1
        ldu #LBUF
        lbra subsnd

; ---------------------------------------------------------------- the screen
        org auto
; The screen as after a start (8656h): 80 x 25, white on black, cleared
scrini: lda #7
        sta FORECOL
        clr BACKCOL
        lda #80
        sta WIDTH
        lda #25
        sta LINES
        sta SCRL2
        clr SCRL1
        clr FKEYDSP
        lda #1
        bsr scrin
        lda CONCTL
        lbra cnsctl

; The sub system's INIT from WIDTH, LINES, SCRL1, SCRL2, FKEYDSP (C8BCh): the
; screen stays
scrset: clra
; ... A = 1: and cleared
scrin:  pshs a
        lbsr outfl
        ldx #SUBBUF+2
        lda #01h
        sta ,x+
        lda BACKCOL
        sta ,x+
        lda WIDTH
        sta ,x+
        lda LINES
        sta ,x+
        lda SCRL1
        sta ,x+
        lda SCRL2
        sta ,x+
        lda FKEYDSP
        sta ,x+
        puls a
        sta ,x+
        lda MONO                ; green only
        sta ,x
        ldb #11
        lbsr subcmd
        clr COLPOS
        lda #1
        sta COLCHG
        rts

; Clear the screen (DA8Bh)
scrcls: clrb
; ... B = which part (0 all, 1 the scroll area, 2 / 3 the page mode screens)
scrclb: lda #02h
        sta SUBBUF+2
        stb SUBBUF+3
        lda BACKCOL
        sta SUBBUF+4
        ldb #5
        lbsr subcmd
        clr COLPOS
        lda #1
        sta COLCHG
        rts

; The cursor to column A, line B (DA6Dh)
locate: pshs d
        lda #12h
        lbsr scrput
        lda ,s
        lbsr scrput
        lda 1,s
        lbsr scrput
        puls d
        sta COLPOS
        rts

; Console control A (DAF9h): bit 0 the cursor shown
cnsctl: sta CONCTL
        sta SUBBUF+3
        lda #0Ch
        sta SUBBUF+2
        ldb #4
        lbra subcmd
cursof: lda CONCTL              ; DAEFh
        anda #0FEh
        bra cnsctl
curson: lda CONCTL              ; DAF6h
        ora #01h
        bra cnsctl

        org auto
; The TAB stops from TABSTOP (86A6h)
tabset: ldx #TABSTOP
        ldu #SUBBUF+3
        ldb #10
.c:     lda ,x+
        sta ,u+
        decb
        bne .c
        lda #0Bh
        sta SUBBUF+2
        ldb #13
        lbra subcmd

; The PF keys from X (86CFh): ten strings, PF1 to PF10, each its length (0-15)
; and its characters (DEFPF 2Ah for each)
pfset:  pshs d,x,y,u
        ldb #1
.k:     stb LBUF+3
        lda ,x+
        sta LBUF+4
        ldu #LBUF+5
        tsta
        beq .s
.c:     ldb ,x+
        stb ,u+
        deca
        bne .c
.s:     lda #2Ah
        sta LBUF+2
        ldb LBUF+4
        addb #5
        pshs x
        lda LBUF+3
        pshs a
        lbsr gcmd
        puls b,x
        incb
        cmpb #10
        bls .k
        puls d,x,y,u,pc

; ROM mode's (the FM-7 manual's table)
pfrom:  fcb 5
        fcc "AUTO "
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
        fcb 0Dh
        fcb 5
        fcc "SAVE"
        fcb 22h
        fcb 13
        fcc "?DATE$,TIME$"
        fcb 0Dh
        fcb 11
        fcc "SCREEN 7,7"
        fcb 0Dh
        fcb 6
        fcc "HARDC"
        fcb 0Dh

; Palette B (0-7) shows colour A (C80Ah)
palset: pshs x
        ldx #0FD38h
        sta b,x
        puls x,pc

; Not in this ROM: the memory page (EB77h), the clock setting (E2E9h)
mpage:
clkset: rts

        org auto
; SCREEN [active planes][, [shown planes][, [page][, page]]]: bit 2 G, 1 R, 0 B
; (FD37h: bits 6-4 the planes not shown, 2-0 those not written). The pages
; (V3.3) are taken and left.
s_screen:
        lda SCRNMK
        pshs a
        lbsr chrgot
        beq .go
        cmpa #','
        beq .d
        lbsr frmbyt
        cmpb #7
        lbhi fcerr
        comb
        andb #07h
        lda ,s
        anda #70h
        pshs b
        ora ,s+
        sta ,s
.d:     lbsr nxtarg
        bcs .p
        cmpb #7
        lbhi fcerr
        comb
        andb #07h
        aslb
        aslb
        aslb
        aslb
        lda ,s
        anda #07h
        pshs b
        ora ,s+
        sta ,s
.p:     lbsr nxtarg
        lbsr nxtarg
.go:    lbsr endchk
        lbsr outfl              ; what was sent drawn first, with the old planes
.w:     lda SUBCTL              ; (PRINT "LOCK":SCREEN 2,3 on DEMO21: the text
        bmi .w                  ; went on to the new plane and moved with the plane)
        puls a
        sta SCRNMK
        sta 0FD37h
        lbra nxtstt

; The clock (E350h): X = hours, minutes, seconds
clkget: lda #3Eh
        sta SUBBUF+2
        ldb #3
        lbsr subcmd
        ldx #SUBBUF+5
        rts

; CLS [0 | 1 | 2 | 3]
s_cls:  beq .z
        lbsr frmbyt
        cmpb #3
        lbhi fcerr
        bra .go
.z:     clrb
.go:    lbsr scrclb
        lbra nxtstt

; LOCATE x, y[, cursor]. y may be the number of lines: the last line (Fujitsu's
; demonstration tape does LOCATE 0,25 on 25 lines to scroll the screen away).
s_locate:
        lbsr frmbyt
        cmpb WIDTH
        lbhs fcerr
        pshs b
        ldb #','
        lbsr synchr
        lbsr frmbyt
        cmpb LINES
        blo .y
        lbhi fcerr
        decb
.y:     puls a
        lbsr locate
        lbsr chrgot
        lbeq nxtstt
        ldb #','
        lbsr synchr
        lbsr frmbyt
        lda CONCTL
        anda #0FEh
        tstb
        beq .c
        ora #01h
.c:     lbsr cnsctl
        lbra nxtstt

        org auto
; COLOR [foreground][, [background][, graphics colour]] (8-15: reversed text; the
; third, V3.3's, is taken and left alone) / COLOR = (palette, colour)
s_color:
        cmpa #TK_EQ
        beq .pal
        cmpa #','
        beq .bk
        lbsr frmbyt
        cmpb #15
        lbhi fcerr
        stb FORECOL
        lda #1
        sta COLCHG
.bk:    lbsr nxtarg
        bcs .g
        cmpb #7
        lbhi fcerr
        stb BACKCOL
.g:     lbsr nxtarg
        bcs .e
        cmpb #7
        lbhi fcerr
.e:     lbra nxtstt
.pal:   lbsr chrget
        ldb #'('
        lbsr synchr
        lbsr frmbyt
        cmpb #7
        lbhi fcerr
        pshs b
        ldb #','
        lbsr synchr
        lbsr frmbyt             ; the colour: the 3 bits the register keeps
        andb #07h               ; (Fujitsu's demonstration tape gives RND*8,
        lda #')'                ; which can round to 8)
        pshs b
        tfr a,b
        lbsr synchr
        puls d                  ; A = the colour, B = the palette
        lbsr palset
        lbra nxtstt

; CONSOLE [first line][, [lines][, [PF keys shown][, colour]]]
s_console:
        lbsr arg1
        bcs .a1
        cmpb LINES
        lbhs fcerr
        stb SCRL1
.a1:    lbsr nxtarg
        bcs .a2
        stb SCRL2
.a2:    lbsr nxtarg
        bcs .a3
        andb #1
        stb FKEYDSP
.a3:    lbsr nxtarg
        bcs .a4
        andb #1
        stb MONO
.a4:    lbsr endchk
        lda LINES               ; the scroll area must fit
        tst FKEYDSP
        beq .f
        suba #2
.f:     suba SCRL1
        lbls fcerr
        cmpa SCRL2
        bhs .ok
        sta SCRL2
.ok:    tst SCRL2
        lbeq fcerr
        lbsr scrset
        clra                    ; the cursor to the scroll area's first line
        ldb SCRL1
        lbsr locate
        lbra nxtstt

        org auto
; WIDTH 40 | 80 [, 20 | 25]
s_width:
        cmpa #','
        beq .l
        lbsr frmbyt
        cmpb #40
        beq .w
        cmpb #80
        lbne fcerr
.w:     stb WIDTH
        lbsr chrgot
        beq .go
.l:     ldb #','
        lbsr synchr
        lbsr frmbyt
        cmpb #25
        beq .n
        cmpb #20
        lbne fcerr
.n:     stb LINES
.go:    lbsr endchk
        clr SCRL1
        lda LINES
        tst FKEYDSP
        beq .s
        suba #2
.s:     sta SCRL2
        lda #1
        lbsr scrin
        lbra nxtstt

; KEY n, string: PF key n / KEY(n) ON | OFF | STOP / KEY LIST
s_key:  cmpa #'('
        lbeq keytrp
        cmpa #TK_LIST
        lbeq keylst
        lbsr frmbyt
        cmpb #1
        lblo fcerr
        cmpb #10
        lbhi fcerr
        stb LBUF+3
        ldb #','
        lbsr synchr
        lbsr frmstr
        lbsr frestr
        cmpa #15
        bls .l
        lda #15
.l:     sta LBUF+4
        ldu #LBUF+5
        tsta
        beq .s
.c:     ldb ,x+
        stb ,u+
        deca
        bne .c
.s:     lda #2Ah
        sta LBUF+2
        ldb LBUF+4
        addb #5
        lbsr gcmdn
        lbra nxtstt

; ---------------------------------------------------------------- graphics
        org auto
; PSET (x, y[, [colour][, function]]) / PRESET (x, y[, colour]) (the manual's
; form; the colour and function may also follow the ")")
s_pset: clrb
        bra pset0
s_preset:
        ldb #1
pset0:  stb LBUF+9
        lda FORECOL
        sta LBUF+8
        ldb #'('
        lbsr synchr
        lbsr frmint
        std GX
        ldb #','
        lbsr synchr
        lbsr frmint
        std GY
        bsr .cf
        ldb #')'
        lbsr synchr
        bsr .cf
        bra .go
.cf:    bsr .cm                 ; [, [colour][, function]] (up to a ")")
        lbsr nxtarg
        bcs .f
        stb LBUF+8
.f:     bsr .cm
        lbsr fnarg
        bcs .r
        stb LBUF+9
.r:     rts
.cm:    lbsr chrgot             ; return from .cf unless at a ","
        cmpa #','
        beq .r
        leas 2,s
        rts
.go:    ldd GX
        std LBUF+4
        std LINEX
        ldd GY
        std LBUF+6
        std LINEY
        ldd #1701h              ; POINT, one
        std LBUF+2
        ldb #10
        lbsr gcmdn
        lbra nxtstt

        org auto
; LINE [@][(x1, y1)]-(x2, y2)[, [function][, [colour][, B | BF]]]
; LINE INPUT: lininp
s_line: cmpa #TK_FUNC
        bne .g
        ldx TP
        lda 1,x
        cmpa #FN_INPUT
        lbne snerr
        leax 1,x
        stx TP
        lbsr chrget
        lbra lininp
.g:     cmpa #'@'               ; (LINE@ is the same)
        bne .g0
        lbsr chrget
.g0:    ldd LINEX               ; from the last point
        std LBUF+5
        ldd LINEY
        std LBUF+7
        lbsr chrgot
        cmpa #'('
        bne .to
        lbsr getxy
        ldd GX
        std LBUF+5
        ldd GY
        std LBUF+7
.to:    ldb #TK_MINUS
        lbsr synchr
        lbsr getxy
        ldd GX
        std LBUF+9
        std LINEX
        ldd GY
        std LBUF+11
        std LINEY
        lda FORECOL
        sta LBUF+3
        clr LBUF+4
        clr LBUF+13
        clr LBUF+14             ; 1: a character's lines
        lbsr chrgot
        beq .go
        ldb #','
        lbsr synchr
        beq .go
        cmpa #','
        beq .c
        ldx #fnwtab             ; a function word, else the colour
        clrb
.fl:    cmpa b,x
        beq .fn
        incb
        cmpb #6
        blo .fl
        lbsr frmevl             ; or a string: lines of its character
        lda FAC1T
        cmpa #3
        beq .chr
        lbsr frcint
        tsta
        lbne fcerr
        stb LBUF+3
        bra .b
.chr:   lbsr frestr
        ldb #' '
        tsta
        beq .ch1
        ldb ,x
.ch1:   stb LBUF+4
        inc LBUF+14
        lbsr nxtarg             ; [, [colour][, B | BF]]
        bcs .b
        stb LBUF+3
        bra .b
.fn:    stb LBUF+4
        lbsr chrget
.c:     lbsr nxtarg             ; the colour
        bcs .b
        stb LBUF+3
.b:     lbsr chrgot             ; B or BF
        beq .go
        ldb #','
        lbsr synchr
        cmpa #'B'
        lbne snerr
        lda #1
        sta LBUF+13
        lbsr chrget
        cmpa #'F'
        bne .go
        lda #2
        sta LBUF+13
        lbsr chrget
.go:    lbsr endchk
        lda #15h
        tst LBUF+14
        beq .g2                 ; CLINE: the same block, character positions
        lda #20h
.g2:    sta LBUF+2
        ldb #14
        lbsr gcmdn
        lbra nxtstt

        org auto
; CONNECT (x, y)-(x, y)[-...][, colour[, function]]
s_connect:
        clr CNT1
        ldx #LBUF+6
.p:     pshs x
        lbsr getxy
        puls x
        ldd GX
        std ,x++
        std LINEX
        ldd GY
        std ,x++
        std LINEY
        inc CNT1
        lda CNT1
        cmpa #30
        lbhi fcerr
        lbsr chrgot
        cmpa #TK_MINUS
        bne .e
        lbsr chrget
        bra .p
.e:     lda CNT1
        cmpa #2
        lblo fcerr
        sta LBUF+5
        lda FORECOL
        sta LBUF+3
        clr LBUF+4
        lbsr nxtarg
        bcs .f
        stb LBUF+3
.f:     lbsr fnarg
        bcs .s
        stb LBUF+4
.s:     lda #16h
        sta LBUF+2
        ldb CNT1
        lda #4
        mul
        addb #6
        lbsr gcmdn
        lbra nxtstt

; PAINT (x, y)[, colour[, boundary colours...]]
s_paint:
        lbsr getxy
        lda FORECOL
        sta LBUF+7
        lbsr nxtarg
        bcs .b
        stb LBUF+7
.b:     ldx #LBUF+9
        clr CNT1
.bl:    pshs x
        lbsr nxtarg
        puls x
        bcs .be
        stb ,x+
        inc CNT1
        lda CNT1
        cmpa #8
        blo .bl
.be:    tst CNT1                ; no boundary: the paint colour
        bne .s
        lda LBUF+7
        sta LBUF+9
        inc CNT1
.s:     lda CNT1
        sta LBUF+8
        ldd GX
        std LBUF+3
        ldd GY
        std LBUF+5
        lda #18h
        sta LBUF+2
        ldb CNT1
        addb #9
        lbsr gcmdn
        lbra nxtstt

        org auto
; SYMBOL (x, y), string, width, height[, [colour][, [angle][, function]]]
s_symbol:
        lbsr getxy
        ldb #','
        lbsr synchr
        lbsr frmstr
        lbsr frestr
        cmpa #80
        bls .l
        lda #80
.l:     sta LBUF+12
        ldu #LBUF+13
        tsta
        beq .w
.c:     ldb ,x+
        stb ,u+
        deca
        bne .c
.w:     ldb #','
        lbsr synchr
        lbsr frmbyt
        stb LBUF+6
        ldb #','
        lbsr synchr
        lbsr frmbyt
        stb LBUF+7
        lda FORECOL
        sta LBUF+3
        clr LBUF+4
        clr LBUF+5
        lbsr nxtarg
        bcs .a
        stb LBUF+3
.a:     lbsr nxtarg             ; 0-3: 90 degrees to the left each
        bcs .f
        cmpb #3
        lbhi fcerr
        stb LBUF+5
.f:     lbsr fnarg
        bcs .s
        stb LBUF+4
.s:     ldd GX
        std LBUF+8
        ldd GY
        std LBUF+10
        lda #19h
        sta LBUF+2
        ldb LBUF+12
        lda LBUF+12
        beq .r
        addb #13
        lbsr gcmdn
.r:     lbra nxtstt

        org auto
; CIRCLE[@] (x, y), r[, [colour][, [ratio][, [start][, [end][, [F | N][, function]]]]]]
; The ratio is the height over the width (0.4495 looks round on the screen); start
; and end are parts of a turn (0 right, 0.25 down, 0.5 left, 0.75 up; the same:
; a whole turn; the whole turns of more are dropped), drawn in 1/60 turn steps as
; short lines (CHAIN; an arc a whole number of them); F fills it (the part of the turn with the centre). WRK: +0 / +2 the radii, +4 the angle, +6 r, +8 colour,
; +10 / +12 the x / y scale (8.8), +14 the function, +15 F. FT5: +0 the start,
; +2 the steps (1/60 turn each; 60: a whole turn), +4 the step at.
s_circle:
        cmpa #'@'               ; (CIRCLE@ is the same)
        bne .a
        lbsr chrget
.a:     lbsr getxy              ; the centre, rounded
        ldb #','
        lbsr synchr
        lbsr frmint
        tsta
        lbmi fcerr
        std WRK+6
        lda FORECOL
        sta WRK+8
        clr WRK+14
        clr WRK+15
        ldd #256
        std WRK+10
        ldd #115                ; 0.4495: round on the screen
        std WRK+12
        clra
        clrb
        std FT5                 ; start and end: a whole turn
        std FT5+2
        lbsr nxtarg
        bcs .r
        stb WRK+8
.r:     lbsr chrgot             ; the ratio
        lbeq .go
        cmpa #','
        lbne snerr
        lbsr chrget
        lbeq .go
        cmpa #','
        lbeq .skip
        lbsr frmnum
        lda FAC1T
        cmpa #2
        bne .re
        ldd FAC1+2
        lbmi fcerr
        tfr b,a                 ; an integer: x 256
        clrb
        bra .k
.re:    tst FAC1+8
        lbmi fcerr
        lda FAC1                ; a real: x 256
        beq .k0
        adda #8
        sta FAC1
.k0:    lbsr frcint
.k:     cmpd #256
        bhi .gt
        std WRK+12              ; flatter: y scaled
        ldd #256
        std WRK+10
        bra .skip
.gt:    std TMP2                ; taller: x scaled by 256 / ratio
        ldd #0FFFFh
        std TMP1
        lbsr udiv16
        ldd TMP1
        std WRK+10
        ldd #256
        std WRK+12
.skip:  lbsr cang               ; the start and the end
        bcs .s2
        std FT5
.s2:    lbsr cang
        bcs .s3
        std FT5+2
.s3:    lbsr chrgot             ; F or N
        beq .go
        cmpa #','
        lbne snerr
        lbsr chrget
        beq .go
        cmpa #','
        beq .fn
        lbsr upcase
        cmpa #'N'
        beq .fn1
        cmpa #'F'
        lbne snerr
        inc WRK+15
.fn1:   lbsr chrget
.fn:    lbsr fnarg              ; the function
        bcs .go
        stb WRK+14
.go:    lbsr endchk
        ldd WRK+6               ; the radii
        ldx WRK+10
        lbsr scal
        std WRK
        ldd WRK+6
        ldx WRK+12
        lbsr scal
        std WRK+2
        lbsr cprep              ; finer radii; 1/60 turn steps
        tst WRK+15
        beq .ol
        lbsr cfill              ; F: filled
        lbra nxtstt
.ol:    clra
        clrb
        std FT5+4               ; the step
        lbsr cangi
        lda WRK+8               ; CHAIN: colour, function (each dot once; a
        sta LBUF+3              ; whole turn ends on its first)
        lda WRK+14
        ora #80h
        ldx FT5+2
        cmpx #60
        bne .o1
        ora #40h
.o1:    sta LBUF+4
        clr LBUF+5
.pt:    lbsr cpt0
        lbsr cadd
        ldd FT5+4               ; on a step, to the last
        cmpd FT5+2
        beq .end
        addd #1
        std FT5+4
        lbsr cangi
        bra .pt
.end:   lbsr cflush
        lbra nxtstt

        org auto
; Fill: in pieces of half a turn at most (each one convex), the outline of
; each (the centre, the points of the edge, the centre) walked into a table of
; each screen line's leftmost and rightmost dot (at ARYEND), then a line of
; dots sent for each. FBUF: +0 the table, +2 the step at, +4 the steps left,
; +6 the steps left of the piece, +8 the screen line
cfill:  ldd ARYEND
        std FBUF
        addd #800
        lbsr chkmem
        clra
        clrb
        std FBUF+2
        ldd FT5+2
        std FBUF+4
.pc:    ldd FBUF+4
        beq .r
        cmpd #30
        bls .1
        ldd #30
.1:     std FBUF+6
        ldd FBUF+4
        subd FBUF+6
        std FBUF+4
        ldx FBUF                ; none on any line yet
        ldb #200
.i:     ldu #7FFFh
        stu ,x++
        ldu #8000h
        stu ,x++
        decb
        bne .i
        ldd GX
        std FT1
        ldd GY
        std FT1+2
        ldd FBUF+2
        lbsr cangi
        lbsr cpt0               ; the centre to the first point
        lbsr cwalk
.a:     ldd FBUF+6              ; the points on (the next piece from the last)
        beq .c
        subd #1
        std FBUF+6
        ldd FBUF+2
        addd #1
        std FBUF+2
        lbsr cangi
        lbsr cpt0
        bsr cwalk
        bra .a
.c:     ldd GX                  ; back to the centre
        ldx GY
        bsr cwalk
        bsr cspan
        bra .pc
.r:     rts

; Send the table's lines (LINE, filled box, a line high)
cspan:  clr FBUF+8
        clr FBUF+9
.l:     ldd FBUF+8
        lslb
        rola
        lslb
        rola
        addd FBUF
        tfr d,x
        ldd ,x
        cmpd 2,x
        bgt .n
        std LBUF+5
        ldd 2,x
        std LBUF+9
        ldd FBUF+8
        std LBUF+7
        std LBUF+11
        lda WRK+8
        sta LBUF+3
        lda WRK+14
        sta LBUF+4
        lda #2
        sta LBUF+13
        lda #15h
        sta LBUF+2
        ldb #14
        lbsr gcmdn
.n:     inc FBUF+9
        lda FBUF+9
        cmpa #200
        blo .l
        rts

; Walk from (FT1, FT1+2) to (D, X) as a line is drawn, widening each screen
; line's entry. FT1: +0 / +2 the dot, +4 / +6 the end; FT2: +0 dx, +2 dy,
; +4 the error, +6 / +7 the steps
cwalk:  std FT1+4
        stx FT1+6
        ldd #0101h
        std FT2+6
        ldd FT1+4
        subd FT1
        bpl .x1
        neg FT2+6
        coma
        comb
        addd #1
.x1:    std FT2
        ldd FT1+6
        subd FT1+2
        bpl .y1
        neg FT2+7
        coma
        comb
        addd #1
.y1:    std FT2+2
        ldd FT2
        subd FT2+2
        std FT2+4
.l:     ldd FT1+2               ; the dot into its line's entry
        cmpd #200
        bhs .s0
        lslb
        rola
        lslb
        rola
        addd FBUF
        tfr d,x
        ldd FT1
        cmpd ,x
        bge .m1
        std ,x
.m1:    cmpd 2,x
        ble .s0
        std 2,x
.s0:    ldd FT1
        cmpd FT1+4
        bne .s
        ldd FT1+2
        cmpd FT1+6
        beq .r
.s:     ldd FT2+4
        lslb
        rola
        pshs d                  ; e2
        addd FT2+2
        ble .nx
        ldd FT2+4
        subd FT2+2
        std FT2+4
        ldb FT2+6
        sex
        addd FT1
        std FT1
.nx:    puls d
        cmpd FT2
        bge .l
        ldd FT2+4
        addd FT2
        std FT2+4
        ldb FT2+7
        sex
        addd FT1+2
        std FT1+2
        bra .l
.r:     rts

        org auto
; "," and a part of a turn (0-1; the whole turns of more are dropped) -> D in
; 1/4096; carry set if left out
cang:   lbsr chrgot
        beq .no
        cmpa #','
        lbne snerr
        lbsr chrget
        beq .no
        cmpa #','
        beq .no
        lbsr frmnum
        lda #4
        lbsr fcvt
        tst FAC1+8
        lbmi fcerr
        lbsr f1to2              ; whole turns go: F-BASIC takes more than 1
        lbsr ffix               ; (Fujitsu's demonstration tape draws a letter
        lbsr fsub               ; from 3 to 0.7)
        lda FAC1
        beq .z
        adda #12
        sta FAC1
.z:     lbsr frcint
        cmpd #4096
        lbhi fcerr
        anda #0Fh
        andcc #0FEh
        rts
.no:    orcc #01h
        rts

        org auto
; The point of the ellipse at the angle WRK+4 -> (D, X)
cpt0:   ldd WRK+4
        addd #1024              ; cos t = sin(t + 1/4 turn)
        lbsr csin
        pshs cc
        ldx WRK
        lbsr umulh
        puls cc
        bcc .p
        coma
        comb
        addd #1
.p:     lbsr cfinx
        addd GX
        pshs d
        ldd WRK+4
        bsr csin
        pshs cc
        ldx WRK+2
        lbsr umulh
        puls cc
        bcc .q
        coma
        comb
        addd #1
.q:     lbsr cfiny
        addd GY
        tfr d,x
        puls d,pc

; The point (D, X) to the CHAIN at LBUF; a full one is sent, its last point
; starting the next
cadd:   pshs d,x
        lda LBUF+5
        cmpa #30
        blo .s
        bsr cflush
        lda LBUF+4              ; (the next goes on from its last dot)
        ora #40h
        sta LBUF+4
        ldd LBUF+6+116
        std LBUF+6
        ldd LBUF+6+118
        std LBUF+8
        lda #1
        sta LBUF+5
.s:     ldb LBUF+5
        lda #4
        mul
        ldx #LBUF+6
        abx
        puls d
        std ,x
        puls d
        std 2,x
        inc LBUF+5
        rts
; Draw the CHAIN at LBUF (2 points or more)
cflush: lda LBUF+5
        cmpa #2
        blo .r
        lda #16h
        sta LBUF+2
        ldb LBUF+5
        lda #4
        mul
        addb #6
        lbra gcmd
.r:     rts

; D = |sin| of the angle D (1/4096 of a turn) x 65535; carry set if negative
csin:   anda #0Fh
        sta FT4+7               ; bit 3: the lower half, bit 2: falling
        anda #03h
        std FT4+4
        lda FT4+7
        bita #04h
        beq .u
        ldd #1024
        subd FT4+4
        std FT4+4
.u:     ldb FT4+5               ; 1/16 of the way to the next in the table
        andb #0Fh
        stb FT4+6
        ldd FT4+4
        lsra
        rorb
        lsra
        rorb
        lsra
        rorb
        lsra
        rorb
        aslb
        ldx #sintab
        abx
        ldd ,x
        tst FT4+6
        beq .s
        ldd 2,x                 ; + (next - this) * f / 16
        subd ,x
        pshs a
        lda FT4+6
        mul
        std FT4+4
        puls b
        lda FT4+6
        mul
        tfr b,a
        clrb
        addd FT4+4
        lsra
        rorb
        lsra
        rorb
        lsra
        rorb
        lsra
        rorb
        addd ,x
.s:     pshs d
        lda FT4+7
        lsra
        lsra
        lsra
        lsra
        puls d,pc

        org auto
; D * X / 65536, rounded (unsigned)
umulh:  pshs d,x
        lda 1,s
        ldb 3,s
        mul
        std FT3+2
        lda ,s
        ldb 2,s
        mul
        std FT3
        lda 1,s
        ldb 2,s
        mul
        addd FT3+1
        std FT3+1
        bcc .1
        inc FT3
.1:     lda ,s
        ldb 3,s
        mul
        addd FT3+1
        std FT3+1
        bcc .2
        inc FT3
.2:     ldd FT3
        tst FT3+2
        bpl .r
        addd #1
.r:     leas 4,s
        rts

        org auto
; sin of 0 to 1/4 turn in 64 steps, x 65535
sintab:
        fdb 00000h, 00648h, 00C90h, 012D5h, 01918h, 01F56h, 02590h, 02BC4h
        fdb 031F1h, 03817h, 03E34h, 04447h, 04A50h, 0504Dh, 0563Eh, 05C22h
        fdb 061F7h, 067BDh, 06D74h, 07319h, 078ADh, 07E2Eh, 0839Ch, 088F5h
        fdb 08E39h, 09368h, 0987Fh, 09D7Fh, 0A267h, 0A736h, 0ABEBh, 0B085h
        fdb 0B504h, 0B968h, 0BDAEh, 0C1D8h, 0C5E3h, 0C9D0h, 0CD9Eh, 0D14Ch
        fdb 0D4DAh, 0D847h, 0DB93h, 0DEBDh, 0E1C5h, 0E4A9h, 0E76Bh, 0EA09h
        fdb 0EC82h, 0EED8h, 0F108h, 0F313h, 0F4F9h, 0F6B9h, 0F853h, 0F9C7h
        fdb 0FB14h, 0FC3Ah, 0FD3Ah, 0FE12h, 0FEC3h, 0FF4Dh, 0FFB0h, 0FFEBh
        fdb 0FFFFh

; D * X / 256, rounded (X < 256; else D)
scal:   cmpx #256
        bhs .r
        pshs x,d
        lda 1,s
        ldb 3,s
        mul
        addd #80h
        sta TMP5
        lda ,s
        ldb 3,s
        mul
        addb TMP5
        adca #0
        leas 4,s
.r:     rts

        org auto
; POINT(x, y): -1 if the dot is set (in any plane), else 0 (off the screen too),
; as the F-BASIC manual has it, not the colour (DEMO21's last scene waits for a
; -1 at the sight's centre). Read through the sub system's TEST command (copies
; of the three planes' bytes to its shared RAM)
f_point:
        ldb #'('
        lbsr synchr
        lbsr frmint
        std GX
        ldb #','
        lbsr synchr
        lbsr frmint
        std GY
        ldb #')'
        lbsr synchr
        ldd GY
        cmpd #200
        bhs .off
        ldd GX
        cmpd #640
        bhs .off
        lda GY+1
        ldb #80
        mul
        pshs d
        ldd GX
        lsra
        rorb
        lsra
        rorb
        lsra
        rorb
        addd ,s++
        tfr d,u
        ldx #SUBBUF+2
        lda #3Fh
        sta ,x+
        ldb #8
.z:     clr ,x+
        decb
        bne .z
        ldd #0D3F0h
.p:     pshs d
        lda #91h                ; copy 1 byte of a plane to D3F0h + the plane
        sta ,x+
        stu ,x++
        puls d
        std ,x++
        pshs d
        ldd #1
        std ,x++
        puls d
        leau 4000h,u
        incb
        cmpb #0F3h
        blo .p
        lda #90h
        sta ,x
        ldb #33
        lbsr subcmd
        ldb GX+1                ; the dot's bit
        andb #7
        lda #80h
.b:     tstb
        beq .c
        lsra
        decb
        bra .b
.c:     ldb SUBBUF+70h          ; blue, red, green
        orb SUBBUF+71h
        orb SUBBUF+72h
        pshs a
        andb ,s+
        beq .v
        ldb #0FFh
        bra .v
.off:   clrb
.v:     sex
        lbra givd

        org auto
; A radius below 127: the radii (WRK, WRK+2) in 1/256 dots (WRK2+4 = 8); else
; whole dots (0). FT5+2: the steps of 1/60 turn, a part of a turn made a whole
; number of them ((span + 34) / 68, at least 1), the end moved: as F-BASIC draws
; them (the letters on Fujitsu's demonstration tape close only so)
cprep:  clr WRK2+4
        ldd WRK+6
        tsta
        bne .g
        cmpb #127
        bhs .g
        ldx WRK+10
        lbsr cr88
        std WRK
        ldb WRK+7
        ldx WRK+12
        lbsr cr88
        std WRK+2
        lda #8
        sta WRK2+4
.g:     ldd FT5+2               ; the steps: end - start in 1/60 turns
        subd FT5
        anda #0Fh
        bne .p
        tstb
        bne .p
        ldb #60                 ; a whole turn
        bra .n
.p:     addd #34
        std TMP1
        ldd #68
        std TMP2
        lbsr udiv16
        ldd TMP1
        bne .n
        incb
.n:     std FT5+2
        rts

        org auto
; Step B (0-60) -> the angle WRK+4: the start + B x 4096 / 60, rounded (B x 68 +
; (B x 4 + 7) / 15), so the quarter turns come out whole
cangi:  pshs b
        lda #68
        mul
        std WRK+4
        puls b
        lslb
        lslb
        addb #7
        clra
.d:     subb #15
        bcs .s
        inca
        bra .d
.s:     tfr a,b
        clra
        addd WRK+4
        addd FT5
        anda #0Fh
        std WRK+4
        rts

        org auto
; B x X (X up to 256) -> D
cr88:   cmpx #256
        bne .m
        tfr b,a
        clrb
        rts
.m:     pshs x
        lda 1,s
        mul
        puls x,pc

; D (from the centre, in WRK2+4's units) -> whole dots, the fraction dropped
; toward the centre (as F-BASIC: the centre rounded, then the dots from it cut
; down, so an ellipse is never taller than its radii; the demonstration tape's
; DEMO2 needs it: the O of its logo is painted from a dot under its inner
; curve, and the car's wheel keeps its top line when the line above is erased)
cfinx:
cfiny:  tst WRK2+4
        beq .r
        tsta
        bpl .p
        coma                    ; - (-D >> 8)
        comb
        addd #1
        tfr a,b
        clra
        negb
        sbca #0
        rts
.p:     tfr a,b
        clra
.r:     rts

; ---------------------------------------------------------------- sound
        org auto
; BEEP [0 | 1]
s_beep: beq .one
        lbsr frmbyt
        tstb
        beq .off
        bsr beepon
        lbra nxtstt
.off:   bsr beepof
        lbra nxtstt
.one:   bsr beep
        lbra nxtstt
beep:   lda #41h                ; DB38h: one beep
        sta IRQST
        rts
beepon: lda #81h                ; DB3Fh
        sta IRQST
        rts
beepof: lda #01h                ; DB44h
        sta IRQST
        rts

        org auto
; SOUND register, data
s_sound:
        lbsr frmbyt
        cmpb #15
        lbhi fcerr
        pshs b
        ldb #','
        lbsr synchr
        lbsr frmbyt
        puls a
        bsr psgset
        lbra nxtstt

; PSG register A = B (EBCFh)
psgset: pshs cc,a
        orcc #50h
        sta PSGDAT
        lda #03h
        sta PSGCMD
        clr PSGCMD
        stb PSGDAT
        lda #02h
        sta PSGCMD
        clr PSGCMD
        puls cc,a,pc

; The PSG quiet (EBE5h)
psgini: pshs d
        clra
        clrb
.l:     bsr psgset
        inca
        cmpa #14
        blo .l
        lda #7
        ldb #0BFh               ; no tone, no noise, port B out
        bsr psgset
        puls d,pc
psgoff: pshs d                  ; the three volumes 0
        clrb
        lda #8
        bsr psgset
        inca
        bsr psgset
        inca
        bsr psgset
        puls d,pc

; Sound's initialization (EC05h, as the F-BASIC analysis manual's 2-3-7): PLAY's
; buffer and the PSG (EC4Dh), BEEP off, the timer's IRQ masked (EC1Bh: PLAY
; stops), then FIRQ and IRQ let in (ANDCC #AFh). A, B, X, Y and U kept.
sndini: pshs a
        bsr plyini
        lbsr beepof
        lbsr tmroff
        puls a
        andcc #0AFh
        rts

; PLAY's buffer and the PSG (EC4Dh): the PSG quiet, its three tones on
plyini: bsr psgini
        pshs d
        lda #7
        ldb #0B8h               ; the three tones
        bsr psgset
        puls d,pc

; PLAY [a][, [b][, c]]: the MML strings on the PSG's three channels together.
; A channel (12 bytes at FBUF): +0 the next character, +2 how many are left,
; +3 octave, +4 length, +5 volume, +6 ticks left, +8 the envelope's shape + 1 (S;
; 0: V's volume), +9 playing, +10 the string.
; A tick is 1/48 of a quarter note.
PTEMPO  equ WRK             ; ticks' delay count (2)
s_play: lbsr play
        lbra nxtstt
; PLAY's strings at TP played, returning: F-BASIC's own address, as programs
; call it so with TP set to their strings (ARABIAN CARPET's music)
        org 0EC72h
play:   ldu #FBUF
        lda #3
        sta CNT2
.ch:    clr 9,u
        clr 10,u
        clr 11,u
        lbsr chrgot
        beq .nx
        cmpa #','
        beq .cm
        pshs u
        lbsr frmstr
        puls u
        ldx FAC1+2
        stx 10,u
        lda ,x
        sta 2,u
        ldx 1,x
        stx ,u
        ldd #0404h              ; O4, L4
        std 3,u
        lda #8
        sta 5,u
        clr 6,u
        clr 7,u
        clr 8,u                 ; no envelope
        lda #1
        sta 9,u
        lbsr chrgot
        beq .nx
.cm:    ldb #','
        lbsr synchr
.nx:    leau 12,u
        dec CNT2
        bne .ch
        lbsr endchk
        ldb #120
        lbsr ptempo
        lbsr plyini
.run:   clr CNT2                ; channels still playing
        clr TMP5
        ldu #FBUF
.cl:    tst 9,u
        beq .cn
        ldd 6,u
        bne .cw
        lbsr mmlnx
        tst 9,u
        beq .cn
.cw:    inc CNT2
.cn:    leau 12,u
        inc TMP5
        lda TMP5
        cmpa #3
        blo .cl
        tst CNT2
        beq .done
        ldx PTEMPO              ; one tick
.d:     pshs a
        puls a
        pshs a
        puls a
        nop
        nop
        nop
        nop
        leax -1,x
        bne .d
        lda FIRQST
        bita #02h
        bne .t
        lbsr psgoff
        lbsr abortt
.t:     ldu #FBUF
        ldb #3
.dl:    tst 9,u
        beq .dn
        ldx 6,u
        beq .dn
        leax -1,x
        stx 6,u
.dn:    leau 12,u
        decb
        bne .dl
        bra .run
.done:  lbsr psgoff
        ldx FBUF+34             ; the temporaries back
        beq .f2
        lbsr frestx
.f2:    ldx FBUF+22
        beq .f1
        lbsr frestx
.f1:    ldx FBUF+10
        beq .f0
        lbsr frestx
.f0:    rts

        org auto
; The tempo B (quarter notes a minute): the delay count of a tick (40 cycles a turn)
ptempo: clra
        std TMP2
        ldd #62500
        std TMP1
        lbsr udiv16
        ldd TMP1
        std PTEMPO
        rts

        org auto
; Channel U (TMP5): the commands up to the next note or rest
mmlnx:  lbsr mmlch
        lbcs .end
        cmpa #' '
        beq mmlnx
        cmpa #'O'
        bne .l
        lbsr mmlnum
        lbcs fcerr
        tstb
        lbeq fcerr
        cmpb #8
        lbhi fcerr
        stb 3,u
        bra mmlnx
.l:     cmpa #'L'
        bne .t
        lbsr mmlnum
        lbcs fcerr
        tstb
        lbeq fcerr
        cmpb #64
        lbhi fcerr
        stb 4,u
        bra mmlnx
.t:     cmpa #'T'
        bne .v
        lbsr mmlnum
        lbcs fcerr
        cmpb #32
        lblo fcerr
        lbsr ptempo
        bra mmlnx
.v:     cmpa #'V'
        lbne .ms
        lbsr mmlnum
        lbcs fcerr
        cmpb #15
        lbhi fcerr
        stb 5,u
        clr 8,u                 ; the fixed volume again
        bra mmlnx
.up:    cmpa #'>'
        bne .dn
        lda 3,u
        cmpa #8
        bhs mmlnx
        inc 3,u
        bra mmlnx
.dn:    cmpa #'<'
        bne .r
        lda 3,u
        cmpa #1
        lbls mmlnx
        dec 3,u
        lbra mmlnx
.r:     cmpa #'R'
        bne .n
        lbsr mmllen
        clrb                    ; quiet
        bra .vol
.n:     suba #'A'
        lblo fcerr
        cmpa #6
        lbhi fcerr
        ldx #.ntab
        ldb a,x                 ; the semitone
        lbsr mmlch              ; # + -
        bcs .nl
        cmpa #'#'
        beq .sh
        cmpa #'+'
        beq .sh
        cmpa #'-'
        beq .fl
        lbsr mmlbk
        bra .nl
.sh:    incb
        bra .nl
.fl:    decb
.nl:    lda 3,u                 ; B (-1..12) and the octave -> the period
        tstb
        bpl .n1
        addb #12
        deca
.n1:    cmpb #12
        blo .n2
        subb #12
        inca
.n2:    sta MN
        lslb
        ldx #.ptab
        abx
        ldd ,x                  ; octave 1's, >> octave - 1
.sf:    dec MN
        ble .p2
        lsra
        rorb
        bra .sf
.p2:    std TMP3
        lda TMP5                ; the tone registers
        lsla
        ldb TMP3+1
        lbsr psgset
        inca
        ldb TMP3
        lbsr psgset
        lbsr mmllen
        ldb 8,u                 ; S: the envelope starts again with the note
        beq .fix
        decb
        lda #13
        lbsr psgset
        ldb #10h                ; the volume follows the envelope
        bra .vol
.fix:   ldb 5,u
.vol:   lda TMP5
        adda #8
        lbra psgset
.end:   clr 9,u
        clrb
        bra .vol
.ms:    cmpa #'M'               ; M1-65535: the envelope's period
        bne .s
        lbsr mmlnum
        lbcs fcerr
        cmpd #0
        lbeq fcerr
        pshs a
        lda #11
        lbsr psgset
        puls b
        inca
        lbsr psgset
        lbra mmlnx
.s:     cmpa #'S'               ; S0-15: the envelope's shape
        lbne .up
        lbsr mmlnum
        lbcs fcerr
        cmpb #15
        lbhi fcerr
        incb
        stb 8,u
        lbra mmlnx
.ntab:  fcb 9, 11, 0, 2, 4, 5, 7        ; A B C D E F G
.ptab:  fdb 2348, 2217, 2092, 1975, 1864, 1759, 1661, 1567, 1479, 1396, 1318, 1244

; The next character of channel U (upper case): carry set at the end
mmlch:  tst 2,u
        beq .e
        ldx ,u
        lda ,x+
        stx ,u
        dec 2,u
        lbsr upcase
        andcc #0FEh
        rts
.e:     orcc #01h
        rts
        org auto
; ... back one
mmlbk:  ldx ,u
        leax -1,x
        stx ,u
        inc 2,u
        rts

; A number in channel U's string -> D (up to 65535; carry set if there is none)
mmlnum: clr CNT1
        clra
        clrb
.l:     tst 2,u
        beq .e
        ldx ,u
        pshs d                  ; the number so far
        ldb ,x
        subb #'0'
        blo .e2
        cmpb #9
        bhi .e2
        leax 1,x
        stx ,u
        dec 2,u
        inc CNT1
        clra
        pshs d                  ; the digit
        ldd 2,s                 ; the number x 10, + the digit
        lslb
        rola
        std 2,s
        lslb
        rola
        lslb
        rola
        addd 2,s
        addd ,s++
        leas 2,s
        bra .l
.e2:    puls d
.e:     tst CNT1
        beq .no
        andcc #0FEh
        rts
.no:    orcc #01h
        rts

; A note's length (a number, dots) -> its ticks (192 / n) at +6
mmllen: lbsr mmlnum
        bcc .n
        ldb 4,u
.n:     tstb
        lbeq fcerr
        cmpb #64
        lbhi fcerr
        stb CNT1
        clra                    ; 192 / n
        ldb #192
        std TMP1
        ldb CNT1
        clra
        std TMP2
        lbsr udiv16
        ldd TMP1
        std 6,u
.dot:   tst 2,u
        beq .r
        ldx ,u
        lda ,x
        cmpa #'.'
        bne .r
        leax 1,x
        stx ,u
        dec 2,u
        ldd 6,u                 ; x 1.5
        lsra
        rorb
        addd 6,u
        std 6,u
        bra .dot
.r:     rts

; ---------------------------------------------------------------- devices
        org auto
; No printer (and no RS-232C) here: LPT0, LLIST, LPRINT, HARDC and TERM are
; Device Unavailable
lpopen: ldb #60                 ; D9A7h: Device Unavailable
        lbra error
lpout1:                         ; D617h
lpcrlf: rts                     ; D64Ah

; Line input (D807h, D7F7h): the screen editor's line into LBUF. D807h with
; DEVNUM (1-16) set reads a line of that file instead (as LINE INPUT #, 0 at the
; end, X = LBUF), the carry set at the file's end (programs such as the K
; Compiler read their source through it)
linin1: ldb DEVNUM
        beq linin2
        lbsr fseli
        clr INPDEV
        clr INPERR
        lbsr fpeek
        bcs .r
        lbsr rdline
        ldx #LBUF
        andcc #0FEh
.r:     rts
linin2: clrb
        lbra getln

; ---------------------------------------------------------------- the file numbers
; Files 1-16 (and 0, LOAD / SAVE's own) are each on a device, kept in FDEVT: CAS0
; (one file at a time, the state in FILEMOD..) or a disk drive (the disk BASIC's
; routines at DSKVEC). CURFN is the file the I/O goes to.

; X = FDEVT entry of CURFN: N set for a disk, Z for a closed file. B lost.
curdev: ldx #FDEVT
        ldb CURFN
        abx
        tst ,x
        rts

; The file B for PRINT # (fselo) / INPUT # (fseli): it becomes CURFN and the
; characters go to it (INPDEV)
fselo:  lda #2
        bra fsel
fseli:  lda #1
fsel:   tstb
        beq .bn
        cmpb MAXFN
        bhi .bn
        stb CURFN
        pshs a
        bsr curdev
        puls a
        beq .no
        bmi .ok                 ; a disk file: its routines check the mode
        cmpa FILEMOD
        bne .bm
.ok:    lda #1
        sta INPDEV
        rts
.bn:    ldb #50                 ; Bad File Number
        lbra error
.no:    ldb #57                 ; File Not Open
        lbra error
.bm:    ldb #51                 ; Bad File Mode
        lbra error

; Open file CURFN on FDRV (FNAME, FNLEN; FTYPE, FASCII to write): A = the mode,
; 1 input, 2 output, 3 append, 4 random (the last two on a disk)
fopen:  pshs a
        bsr curdev
        bne .fao
        lda FDRV
        bmi .dsk
        puls a
        cmpa #1
        beq .ci
        cmpa #2
        bne .bm
        lbsr cwopen
        bra .set
.ci:    lbsr fsrch
.set:   bsr curdev
        lda FDRV
        sta ,x
        rts
.dsk:   puls a
        ldx DSKVEC
        ldb CURFN
        jsr [DV_OPEN,x]
        bra .set
.fao:   ldb #52                 ; File Already Open
        lbra error
.bm:    ldb #51
        lbra error

; Documented entries (CEDCh, CEDFh): file 0 for input / output
fopenr: clr CURFN
        lda #1
        bra fopen
fopenw: clr CURFN
        lda #2
        bra fopen

        org auto
; Close file CURFN
fclos1: clr INPDEV
        lbsr curdev
        beq .r
        lda ,x
        clr ,x
        tsta
        bmi .d
        lda FILEMOD
        cmpa #2
        bne .c
        lbsr cwclose
.c:     clr FILEMOD
.r:     rts
.d:     ldx DSKVEC
        ldb CURFN
        jmp [DV_CLOSE,x]

; Close file [DEVNUM] (CE4Bh): 1-16; 17, BASIC's own, is file 0 here
fclosd: ldb DEVNUM
        cmpb #17
        bne .n
        clrb
.n:     cmpb #16
        bhi .bn
        stb CURFN
        lbsr fclos1
        clr CURFN
        rts
.bn:    ldb #50                 ; Bad File Number
        lbra error

; Close every file (CE81h)
fclose: clrb
.l:     stb CURFN
        pshs b
        bsr fclos1
        puls b
        incb
        cmpb #16
        bls .l
        clr CURFN
        rts

; File 0 is forgotten (an error, BREAK, the command level), nothing written
fdrop0: clr CURFN
        lbsr curdev
        beq .r
        lda ,x
        clr ,x
        tsta
        bmi .d
        clr FILEMOD
.r:     rts
.d:     ldx DSKVEC
        clrb
        jmp [DV_DROP,x]

; A byte of file CURFN: carry set at its end. B, X kept.
cgetb:  pshs b,x
        lbsr curdev
        bmi .d
        lbsr casgetb
        puls b,x,pc
.d:     ldx DSKVEC
        ldb CURFN
        jsr [DV_GETC,x]
        puls b,x,pc

; The next byte of file CURFN without taking it: carry set at the end. B, X kept.
fpeek:  pshs b,x
        lbsr curdev
        bmi .d
        lbsr casgetb
        bcs .r
        dec FILEPOS             ; (casgetb leaves it in the buffer)
.r:     puls b,x,pc
.d:     ldx DSKVEC
        ldb CURFN
        jsr [DV_PEEK,x]
        puls b,x,pc

; A to file CURFN. Everything kept.
cputb:  pshs d,x
        lbsr curdev
        bmi .d
        lda ,s
        lbsr casputb
        puls d,x,pc
.d:     ldx DSKVEC
        lda ,s
        ldb CURFN
        jsr [DV_PUTC,x]
        puls d,x,pc

        org auto
; A character to the open file (INPDEV FFh: only counted, for EDIT)
fputc:  pshs cc,d,x
        ldb INPDEV
        cmpb #0FFh
        bne .f
        ldx EDCNT
        leax 1,x
        stx EDCNT
        puls cc,d,x,pc
.f:     lbsr cputb
        cmpa #0Dh
        bne .r
        lda #0Ah
        lbsr cputb
.r:     puls cc,d,x,pc

; A character from the open file: Input Past End after the last
fgetc:  lbsr cgetb
        bcs .e
        rts
.e:     ldb #54
        lbra error

; EOF(n): A = FFh at the end of the file, else 0
fileof: lbsr frcint
        lbsr fseli
        clr INPDEV
        lbsr curdev
        bmi .d
.t:     ldb FILEPOS
        cmpb FILELEN
        blo .no
        tst FILEEOF
        bne .yes
        lbsr crnext
        bra .t
.yes:   lda #0FFh
        rts
.no:    clra
        rts
.d:     ldx DSKVEC
        ldb CURFN
        jmp [DV_EOF,x]

; LOF(n): D (0 on CAS0:)
filelof:
        lbsr frcint
        lbsr fseli
        clr INPDEV
        lbsr curdev
        bmi .d
        clra
        clrb
        rts
.d:     ldx DSKVEC
        ldb CURFN
        jmp [DV_LOF,x]

        org auto
; A field of the file to LBUF (INPUT #): spaces and line ends before it are
; skipped; it ends at ",", ":" or the line's end ("..." may hold them), a
; number's at a space too
rdfld:  ldx #LBUF
.sk:    lbsr fgetc
        cmpa #' '
        beq .sk
        cmpa #0Dh
        beq .sk
        cmpa #0Ah
        beq .sk
        cmpa #'"'
        bne .raw
        bsr .st
.q:     lbsr cgetb
        bcs .end
        cmpa #0Dh
        beq .end
        bsr .st
        cmpa #'"'
        bne .q
.t:     lbsr cgetb              ; to the "," or the line's end
        bcs .end
        cmpa #','
        beq .end
        cmpa #':'
        beq .end
        cmpa #0Dh
        beq .end
        bra .t
.raw:   cmpa #','
        beq .end
        cmpa #':'
        beq .end
        cmpa #0Dh
        beq .end
        cmpa #1Ah               ; the end of a disk file's text
        beq .end
        cmpa #' '               ; a space ends a number
        bne .rs
        ldb LETTYP
        cmpb #3
        bne .ns
.rs:    bsr .st
        lbsr cgetb
        bcs .end
        bra .raw
.end:   clr ,x
        cmpa #0Dh
        beq skiplf
        rts
.ns:    lbsr fpeek              ; a number's spaces, and the "," or ":" after them
        bcs .end
        cmpa #' '
        beq .nc
        cmpa #','
        beq .nc
        cmpa #0Dh               ; (and the line's end)
        beq .nc
        cmpa #':'
        bne .end
.nc:    lbsr cgetb
        cmpa #' '
        beq .ns
        bra .end
.st:    cmpx #LBUF+250
        bhs .s1
        sta ,x+
.s1:    rts

; The LF after a CR read from the file goes too
skiplf: pshs a
        lbsr fpeek
        bcs .n
        cmpa #0Ah
        bne .n
        lbsr cgetb
.n:     puls a,pc

; A line of the file to LBUF (LINE INPUT #)
rdline: ldx #LBUF
        lbsr fgetc
        cmpa #0Ah
        bne .c
.l:     lbsr cgetb
        bcs .e
.c:     cmpa #0Dh
        beq .e
        cmpx #LBUF+250
        bhs .l
        sta ,x+
        bra .l
.e:     clr ,x
        lbra skiplf

; ---------------------------------------------------------------- files
        org auto
; The file name in the string at TP ("CAS0:" or "0:".."3:" may come first) ->
; FDRV (else the default device), FNAME (8, spaces after), FNLEN. No string (the
; end of the statement): no name.
getfnm: lbsr chrgot
        beq getfn0
        lbsr frmstr
; ... the name in FAC1's string
getfn2: lbsr frestr
        sta TMP5
        ldb DEFDEV
        stb FDRV
        cmpa #2
        blo .nm
        ldb 1,x
        cmpb #':'
        bne .c5
        ldb ,x                  ; "d:"
        subb #'0'
        cmpb MAXDRV
        bhi .dev
        orb #80h
        stb FDRV
        leax 2,x
        suba #2
        sta TMP5
        bra .nm
.c5:    cmpa #5
        blo .nm
        ldb 4,x
        cmpb #':'
        bne .nm
        ldd ,x
        cmpd #4341h             ; "CA"
        bne .dev
        ldd 2,x
        cmpd #5330h             ; "S0"
        bne .dev
        ldb #02h
        stb FDRV
        leax 5,x
        lda TMP5
        suba #5
        sta TMP5
.nm:    tst FDRV
        bpl .ok
        ldd DSKVEC              ; a disk needs the disk BASIC
        beq .dev
.ok:    bsr fnclr
        ldb TMP5
        cmpb #8
        bls .c
        ldb #8
.c:     stb FNLEN
        ldu #FNAME
        tstb
        beq .r
.cl:    lda ,x+
        sta ,u+
        decb
        bne .cl
.r:     rts
.dev:   ldb #60                 ; Device Unavailable
        lbra error
getfn0: clr FNLEN
        lda DEFDEV
        sta FDRV
fnclr:  ldu #FNAME
        ldb #8
        lda #' '
.l:     sta ,u+
        decb
        bne .l
        rts

        org auto
; Open the cassette file FNAME for output (FTYPE, FASCII): the header is written
cwopen: tst FILEMOD
        beq .ok
        ldb #52                 ; File Already Open
        lbra error
.ok:    ldx #FNAME
        ldu #CASHDR
        ldb #8
.c:     lda ,x+
        sta ,u+
        decb
        bne .c
        lda FTYPE
        sta ,u+
        lda FASCII
        sta ,u+
        ldb #10
.z:     clr ,u+
        decb
        bne .z
        lbsr motron
        clrb                    ; a leader of 256
        lbsr cwlead
        clra
        ldb #20
        ldx #CASHDR
        lbsr cwblk
        lbsr motrof
        clr FILELEN
        lda #2
        sta FILEMOD
        rts

        org auto
; B (0: 256) leader bytes
cwlead: lda #0FFh
.l:     lbsr cwbyte
        decb
        bne .l
        rts

; A block: A = the type, B = the length, X = the data
cwblk:  pshs d,x
        lda #01h
        lbsr cwbyte
        lda #3Ch
        lbsr cwbyte
        lda ,s
        sta CASSUM
        lbsr cwbyte
        lda 1,s
        lbsr cwbyte
        adda CASSUM
        sta CASSUM
        ldb 1,s
        beq .ck
        ldx 2,s
.d:     lda ,x+
        lbsr cwbyte
        adda CASSUM
        sta CASSUM
        decb
        bne .d
.ck:    lda CASSUM
        lbsr cwbyte
        lda #0FFh
        lbsr cwbyte
        lbsr cwbyte
        puls d,x,pc

; A to the cassette file being written (a block of 255 at a time). All registers kept.
casputb:
        pshs d,x
        ldb FILELEN
        ldx #CASBUF
        abx
        sta ,x
        incb
        stb FILELEN
        cmpb #255
        blo .r
        bsr cwflush
.r:     puls d,x,pc

; The data waiting: a block
cwflush:
        ldb FILELEN
        beq .r
        lbsr motron
        ldb #32
        bsr cwlead
        lda #01h
        ldb FILELEN
        ldx #CASBUF
        bsr cwblk
        lbsr motrof
        clr FILELEN
.r:     rts

; The end of the file being written
cwclose:
        bsr cwflush
        lbsr motron
        ldb #32
        bsr cwlead
        lda #0FFh
        clrb
        ldx #CASBUF
        bsr cwblk
        lbsr motrof
        clr FILEMOD
        rts

        org auto
; Read a block: A = its type, B = its length, the data at CASBUF. A checksum that
; does not match is a Device I/O Error.
crblk:  lbsr crbyte
        cmpa #01h
        bne crblk
.s2:    lbsr crbyte
        cmpa #3Ch
        beq .ok
        cmpa #01h
        beq .s2
        bra crblk
.ok:    lbsr crbyte
        sta TMP5
        sta CASSUM
        lbsr crbyte
        sta CASCNT
        adda CASSUM
        sta CASSUM
        ldb CASCNT
        ldx #CASBUF
        tstb
        beq .ck
.d:     lbsr crbyte
        sta ,x+
        adda CASSUM
        sta CASSUM
        decb
        bne .d
.ck:    lbsr crbyte
        cmpa CASSUM
        bne .err
        clr CASERR
        lda TMP5
        ldb CASCNT
        rts
.err:   lbsr motrof
        lda #1
        sta CASERR
        clr FILEMOD
        ldb #53                 ; Device I/O Error
        lbra error

; Find the header of FNAME (any file if FNLEN is 0) and open it for input. In direct
; mode a line, "Searching", then "Skip :name" for each passed, "Found:name"; from a
; program nothing.
fsrch:  tst FILEMOD
        beq .s
        ldb #52
        lbra error
.s:     bsr .dir
        bne .m
        lbsr crdo
        ldx #.srm
        ldb #9
        bsr .out
.m:     lbsr motron
.l:     bsr crblk
        tsta
        bne .l
        cmpb #20
        bne .l
        tst FNLEN
        beq .f
        ldx #CASBUF
        ldu #FNAME
        ldb #8
.c:     lda ,x+
        cmpa ,u+
        bne .sk
        decb
        bne .c
.f:     lbsr motrof
        ldx #.fm                ; "Found:name"
        bsr .msg
        ldx #CASBUF
        ldu #CASHDR
        ldb #20
.h:     lda ,x+
        sta ,u+
        decb
        bne .h
        lda CASHDR+8
        sta FTYPE
        lda CASHDR+9
        sta FASCII
        clr FILELEN
        clr FILEPOS
        clr FILEEOF
        lda #1
        sta FILEMOD
        rts
.sk:    ldx #.sm                ; "Skip :name", and on
        bsr .msg
        bra .l
.msg:   bsr .dir
        bne .r
        ldb #6
        lbsr strout2
        ldx #CASBUF
        ldb #8
.out:   lbsr strout2
        lbsr crdo
        lbra outfl              ; on the screen now, not when the file is in
.dir:   ldd CURLIN              ; Z set in direct mode
        cmpd #0FFFFh
.r:     rts
.fm:    fcc "Found:"
.sm:    fcc "Skip :"
.srm:   fcc "Searching"

; The next block of the file being read
crnext: lbsr motron
        lbsr crblk
        pshs a
        lbsr motrof
        puls a
        cmpa #01h
        beq .d
        lda #1                  ; the end (or another file)
        sta FILEEOF
        rts
.d:     stb FILELEN
        clr FILEPOS
        rts

; A byte of the cassette file being read: carry set at its end. B, X kept.
casgetb:
        pshs b,x
.t:     ldb FILEPOS
        cmpb FILELEN
        bhs .nb
        ldx #CASBUF
        abx
        lda ,x
        inc FILEPOS
        andcc #0FEh
        puls b,x,pc
.nb:    tst FILEEOF
        bne .eof
        bsr crnext
        bra .t
.eof:   orcc #01h
        puls b,x,pc

; ---------------------------------------------------------------- the statements
        org auto
; OPEN "I" | "O" | "A" | "R", [#]n, "file"  /  OPEN "file" FOR INPUT | OUTPUT |
; APPEND AS [#]n
s_open: lbsr frmstr
        lbsr chrgot
        cmpa #TK_FOR
        beq .new
        lbsr frestr
        tsta
        lbeq fcerr
        lda ,x
        lbsr upcase
        ldx #.modes
        ldb #1
.ml:    cmpa ,x+
        beq .m
        incb
        cmpb #4
        bls .ml
        ldb #51                 ; Bad File Mode
        lbra error
.m:     pshs b
        ldb #','
        lbsr synchr
        cmpa #'#'
        bne .n1
        lbsr chrget
.n1:    lbsr frmbyt
        pshs b
        ldb #','
        lbsr synchr
        lbsr getfnm
        bra .op
.new:   ldx DSKVEC              ; the FOR form: the disk BASIC's
        lbeq snerr
        jsr [DV_OPFOR,x]
        pshs d
.op:    lbsr endchk
        puls b
        tstb
        beq .bn
        cmpb MAXFN
        bhi .bn
        stb CURFN
        lda #1                  ; a data file in ascii (random: binary)
        sta FTYPE
        lda #0FFh
        sta FASCII
        puls a
        cmpa #4
        bne .o
        clr FASCII
.o:     lbsr fopen
        lbra nxtstt
.bn:    ldb #50                 ; Bad File Number
        lbra error
.modes: fcc "IOAR"

        org auto
; CLOSE [[#]n[, [#]n]...]
s_close:
        beq .all
.l:     cmpa #'#'
        bne .n
        lbsr chrget
.n:     lbsr frmbyt
        cmpb MAXFN
        bhi .bn
        stb CURFN
        lbsr fclos1
        lbsr chrgot
        beq .r
        ldb #','
        lbsr synchr
        bra .l
.all:   lbsr fclose
.r:     lbra nxtstt
.bn:    ldb #50
        lbra error

; FILES ["device"][, L]: the files of a disk (or the cassette's, until BREAK)
s_files:
        lda DEFDEV
        sta FDRV
        lbsr chrgot
        beq .go
        cmpa #','
        beq .l
        lbsr frmstr
        lbsr getfn2
        lbsr chrgot
        beq .go
.l:     ldb #','                ; L (the printer too): there is none
        lbsr synchr
        cmpa #'L'
        lbne snerr
        lbsr chrget
.go:    lbsr endchk
        lda FDRV
        bpl .cas
        ldx DSKVEC
        jsr [DV_FILES,x]
        lbra nxtstt
.cas:   lbsr motron
.h:     lbsr crblk
        tsta
        bne .h
        cmpb #20
        bne .h
        ldx #CASBUF
        ldb #8
        lbsr strout2
        lda #' '
        lbsr outchr
        lda CASBUF+8
        adda #'0'
        lbsr outchr
        lda #' '
        lbsr outchr
        lda #'B'
        tst CASBUF+9
        beq .b
        lda #'A'
.b:     lbsr outchr
        lbsr crdo
        lbsr outfl              ; each name as it is found
        bra .h

; KILL "file" / GET [#]n[, record] / PUT [#]n[, record]: the disk BASIC's
s_kill: ldb #DV_KILL
        bra dskst
s_get:  ldb #DV_GET
        bra dskgp
s_put:  ldb #DV_PUT
dskgp:  cmpa #'@'               ; GET@ / PUT@: the screen
        lbeq gpat
dskst:  ldx DSKVEC
        beq .no
        abx
        jmp [,x]
.no:    ldb #60                 ; Device Unavailable
        lbra error

        org auto
; GET@ / PUT@ [A] (x1, y1)-(x2, y2), array[, G[, colours...] | , function[, colour]
; | , colour]: the screen's characters (with their attributes: @A) or dots (G or
; a function; the three planes: @A) to an array and back, through the sub
; system's GCBLK1/2, PCBLK1/2, GGBLK1/2 and PGBLK1/2, in the manual's layout.
; WRK: +0 X1, +2 Y1, +4 X2, +6 Y2, +8 bit 0 @A, bit 1 dots, bit 7 PUT, +9 the
; colour, +10 the function, +11 the array's elements, +13 their bytes, +15 the
; colours GET@ G looks for
gpat:   clr WRK+8
        cmpb #DV_PUT
        bne .g
        lda #80h
        sta WRK+8
.g:     lbsr chrget             ; after the "@"
        lbsr upcase
        cmpa #'A'
        bne .xy
        inc WRK+8
        lbsr chrget
.xy:    lbsr getxy
        ldd GX
        std WRK
        ldd GY
        std WRK+2
        ldb #TK_MINUS
        lbsr synchr
        lbsr getxy
        ldd GX
        std WRK+4
        ldd GY
        std WRK+6
        ldb #','
        lbsr synchr
        lbsr aryget
        stx WRK+11
        std WRK+13
        lda FORECOL
        sta WRK+9
        clr WRK+10
        tst WRK+8
        lbmi gput
        ; GET@: G and the colours
        clr WRK+15
        lbsr chrgot
        beq .go
        ldb #','
        lbsr synchr
        lbsr upcase
        cmpa #'G'
        lbne snerr
        lda WRK+8
        ora #02h
        sta WRK+8
        lbsr chrget
        lda WRK+8               ; (GET@A: no colours)
        bita #01h
        bne .go
.cl:    lbsr nxtarg             ; up to 8
        bcs .cd
        lda WRK+15
        cmpa #8
        lbhs fcerr
        ldx #LBUF+12
        andb #7
        stb a,x
        inc WRK+15
        bra .cl
.cd:    tst WRK+15              ; none: all but the background
        bne .go
        ldx #LBUF+12
        clrb
.ca:    cmpb BACKCOL
        beq .cn
        lda WRK+15
        stb a,x
        inc WRK+15
.cn:    incb
        cmpb #8
        blo .ca
.go:    lbsr endchk
        lbsr gpsize             ; room for it
        cmpd WRK+13
        lbhi fcerr
        lbsr gpbox
        lda WRK+8
        anda #03h
        ldx #.cmds
        lda a,x
        sta LBUF+2
        cmpa #1Bh               ; GGBLK1: the colours
        bne .s
        lda WRK+15
        sta LBUF+11
        addb WRK+15
        incb
.s:     lbsr gcmd
        tsta
        lbne fcerr
        ldu WRK+11
        ldy WRK+13
.rx:    ldx #SUBBUF+4           ; the block's bytes to the array
        ldb SUBBUF+3
        beq .nx
.c:     cmpy #0
        lbeq fcerr              ; the array is too small
        leay -1,y
        lda ,x+
        sta ,u+
        decb
        bne .c
.nx:    lda SUBBUF+1            ; more: CONT
        bpl .end
        lda #64h
        sta LBUF+2
        ldb #3
        pshs y,u
        lbsr gcmd
        puls y,u
        tsta
        lbne fcerr
        bra .rx
.end:   lbra nxtstt
.cmds:  fcb 06h, 08h, 1Bh, 1Dh  ; GCBLK1, GCBLK2, GGBLK1, GGBLK2

; PUT@: a colour (characters), or a function and a colour (dots)
gput:   lbsr chrgot
        beq .n
        ldb #','
        lbsr synchr
        ldx #fnwtab
        clrb
.f:     cmpa b,x
        beq .fn
        incb
        cmpb #6
        blo .f
        lda WRK+8               ; a colour: PUT@ only
        bita #01h
        lbne snerr
        lbsr frmint
        andb #7
        stb WRK+9
        bra .n
.fn:    stb WRK+10
        lda WRK+8
        ora #02h
        sta WRK+8
        lbsr chrget
        lda WRK+8               ; (PUT@A: no colour)
        bita #01h
        bne .n
        lbsr nxtarg
        bcs .n
        andb #7
        stb WRK+9
.n:     lbsr endchk
        lbsr gpsize             ; the bytes it takes
        cmpd WRK+13
        lbhi fcerr
        std WRK+13
        lbsr outfl
        lbsr gpbox
        lda WRK+8
        anda #03h
        ldx #.cmds
        lda a,x
        sta LBUF+2
        lda WRK+8
        bita #02h
        bne .d
        lda WRK+9               ; PCBLK1 / 2: +7 the attribute, +8 B
        sta LBUF+7
        ldu #LBUF+8
        lda #119
        bra .s
.d:     lda WRK+9               ; PGBLK1 / 2: +B the colour, +C F, +D B
        sta LBUF+11
        lda WRK+10
        sta LBUF+12
        ldu #LBUF+13
        lda #114
.s:     bsr gpblk
.l:     ldd WRK+13              ; the rest: CONT
        beq .end
        lda #64h
        sta LBUF+2
        ldu #LBUF+3
        lda #120
        bsr gpblk
        bra .l
.end:   lbra nxtstt
.cmds:  fcb 07h, 09h, 1Ch, 1Eh  ; PCBLK1, PCBLK2, PGBLK1, PGBLK2

; The block at LBUF with its count at U and up to A of the bytes left (WRK+13,
; from WRK+11) after it; S' set while more are left. A sub system error is an
; Illegal Function Call.
gpblk:  pshs a
        ldd WRK+13
        tsta
        bne .m
        cmpb ,s
        bls .k
.m:     ldb ,s
.k:     stb ,s                  ; the count
        stb ,u+
        ldd WRK+13
        subb ,s
        sbca #0
        std WRK+13
        ldx WRK+11
        ldb ,s+
        beq .e
.c:     lda ,x+
        sta ,u+
        decb
        bne .c
.e:     stx WRK+11
        clr LBUF
        clr LBUF+1
        ldd WRK+13
        beq .snd
        lda #80h
        sta LBUF+1
.snd:   tfr u,d
        subd #LBUF
        ldu #LBUF
        lbsr subsnd
        lbsr subrcv
        tsta
        lbne fcerr
        rts

        org auto
; The box (WRK) to LBUF+3: characters as bytes (B = 7), dots as words (B = 11)
gpbox:  lda WRK+8
        bita #02h
        bne .d
        lda WRK                 ; characters: 0-255
        ora WRK+2
        ora WRK+4
        ora WRK+6
        lbne fcerr
        lda WRK+1
        sta LBUF+3
        lda WRK+3
        sta LBUF+4
        lda WRK+5
        sta LBUF+5
        lda WRK+7
        sta LBUF+6
        ldb #7
        rts
.d:     ldx #WRK
        ldu #LBUF+3
        ldb #8
.c:     lda ,x+
        sta ,u+
        decb
        bne .c
        ldb #11
        rts

; The bytes PUT@ takes for the box (WRK) in D: a byte a character (two with
; @A), a bit a dot ((dots + 7) / 8, three times with @A)
gpsize: ldd WRK+4               ; width
        subd WRK
        bpl .w
        coma
        comb
        addd #1
.w:     addd #1
        cmpd #640
        lbhi fcerr
        std TMP1
        ldd WRK+6               ; height
        subd WRK+2
        bpl .h
        coma
        comb
        addd #1
.h:     addd #1
        cmpd #200
        lbhi fcerr
        tfr d,y
        clr CNT2                ; width x height in CNT2:D
        clra
        clrb
.m:     addd TMP1
        bcc .mc
        inc CNT2
.mc:    leay -1,y
        bne .m
        pshs a
        lda WRK+8
        bita #02h
        puls a
        bne .dt
        pshs a                  ; characters
        lda WRK+8
        bita #01h
        puls a
        beq .r
        lslb
        rola
.r:     rts
.dt:    addd #7                 ; dots: (n + 7) / 8
        bcc .d1
        inc CNT2
.d1:    lsr CNT2
        rora
        rorb
        lsr CNT2
        rora
        rorb
        lsr CNT2
        rora
        rorb
        pshs a
        lda WRK+8
        bita #01h
        puls a
        beq .r
        std TMP1                ; x 3
        lslb
        rola
        addd TMP1
        rts

        org auto
; The numeric array named at TP: X = its first element, D = the bytes of its
; elements. Not there: Illegal Function Call; a string array: Type Mismatch.
aryget: lbsr getnam
        lda VALTYP
        cmpa #3
        lbeq tmerr
        ldx ARYTAB
.f:     cmpx ARYEND
        lbhs fcerr
        lda ,x
        cmpa VALTYP
        bne .nx
        ldb 1,x
        cmpb NAMLEN
        bne .nx
        leau 2,x
        ldy #NAME
.c:     lda ,u+
        cmpa ,y+
        bne .nx
        decb
        bne .c
        ldd ,u++                ; found: its end
        leay d,u
        ldb ,u+                 ; the subscripts
        clra
        lslb
        rola
        leax d,u                ; the first element
        pshs x
        tfr y,d
        subd ,s++
        rts
.nx:    ldb 1,x
        leax 2,x
        abx
        ldd ,x++
        leax d,x
        bra .f

; MOTOR [ON | OFF]
s_motor:
        beq .tog
        cmpa #TK_ON
        beq .on
        cmpa #TK_OFF
        lbne snerr
        lbsr chrget
        lbsr motrof
        lbra nxtstt
.on:    lbsr chrget
        lbsr motron
        lbra nxtstt
.tog:   lda CASOSH
        bita #02h
        beq .t1
        lbsr motrof
        lbra nxtstt
.t1:    lbsr motron
        lbra nxtstt

; SKIPF ["name"]: past that cassette file (or the next one)
s_skipf:
        lbsr getfnm
        lbsr endchk
        lda #02h
        sta FDRV
        clr CURFN
        lda #1
        lbsr fopen
.l:     lbsr cgetb
        bcc .l
        lbsr fclos1
        lbra nxtstt

        org auto
; SAVE "name"[, A]  /  SAVEM "name", start, end, run
s_save: cmpa #'M'
        beq savem
        lbsr getfnm
        clr FASCII
        lbsr chrgot
        beq .go
        ldb #','
        lbsr synchr
        cmpa #'A'
        lbne snerr
        lbsr chrget
        lda #0FFh
        sta FASCII
.go:    lbsr endchk
        lbsr savbas
        lbra nxtstt

; Save the program (CDD1h) as file 0: binary, or ascii if FASCII is FFh
savbas: clr FTYPE
        clr CURFN
        lda #2
        lbsr fopen
        tst FASCII
        bne .asc
        lda #0FFh               ; not protected
        lbsr cputb
        lda UNLIST
        lbsr cputb
        lda UNLIST+1
        lbsr cputb
        ldx TXTTAB
.b:     cmpx VARTAB
        bhs .e
        lda ,x+
        lbsr cputb
        bra .b
.e:     lbra fclos1
.asc:   lda #1
        sta INPDEV
        ldx TXTTAB
.l:     ldd ,x
        beq .ae
        pshs x
        lbsr listln
        puls x
        ldx ,x
        bra .l
.ae:    clr INPDEV
        lbra fclos1

savem:  lbsr chrget
        lbsr getfnm
        ldb #','
        lbsr synchr
        lbsr frmadr
        std WRK2
        ldb #','
        lbsr synchr
        lbsr frmadr
        std WRK2+2
        ldb #','
        lbsr synchr
        lbsr frmadr
        std WRK2+4
        lbsr endchk
        lbsr savmac
        lbra nxtstt

        org auto
; Save machine code (CE1Bh): WRK2 the first byte, WRK2+2 the last, WRK2+4 the start
savmac: lda #2
        sta FTYPE
        clr FASCII
        clr CURFN
        lda #2
        lbsr fopen
        clra
        lbsr cputb
        ldd WRK2+2              ; the length
        subd WRK2
        addd #1
        lbsr .wd
        ldd WRK2
        lbsr .wd
        ldx WRK2
.b:     lda ,x
        lbsr cputb
        cmpx WRK2+2
        beq .e
        leax 1,x
        bra .b
.e:     lda #0FFh
        lbsr cputb
        clra
        lbsr cputb
        lbsr cputb
        ldd WRK2+4
        bsr .wd
        lbra fclos1
.wd:    lbsr cputb
        tfr b,a
        lbra cputb

; Save machine code (CE1Bh), as documented: on the stack the start address
; (entry), the last byte, the first byte, then where to return; the name FNAME
; (FNLEN) on device FDEV
dsavem: puls d
        std WRK2+4
        puls d
        std WRK2+2
        puls d
        std WRK2
        lda FDEV
        sta FDRV
        lbra savmac

; ", R" at TP: RFLAG
getr:   clr RFLAG
        lbsr chrgot
        beq .r
        ldb #','
        lbsr synchr
        cmpa #'R'
        lbne snerr
        lbsr chrget
        lda #1
        sta RFLAG
.r:     rts

; LOAD ["name"][, R]  /  LOADM ["name"][, offset][, R]. Without R the files are
; closed.
s_load: cmpa #'M'
        lbeq loadm
        cmpa #'?'
        lbeq loadq
        lbsr getfnm
        bsr getr
        lbsr endchk
        tst RFLAG
        bne .k
        lbsr fclose
.k:     lbsr loadpg
        lbsr clrvar
        tst RFLAG
        lbne runprg
        lbra ready

        org auto
; Load a BASIC program (CF77h): the file FNAME, binary or ascii, in place of the
; program there
loadpg: lbsr opnbas
        ldx TXTTAB              ; the old program goes
        clr ,x
        clr 1,x
        leax 2,x
        stx VARTAB
        stx ARYTAB
        stx ARYEND
        clr AUTOF
        clr PROTECT
        tst FASCII
        beq .bin
        bsr mergea
        lbra fclos1
.bin:   ldx TXTTAB
; The binary lines of the open file to X on, then the link of 0 (CHAIN MERGE: the
; end of the program)
ldbin:  lbsr cgetb              ; FFh (FEh: protected, not read here)
        bcs .e
        cmpa #0FFh
        bne .bm
        lbsr cgetb              ; the UNLIST line
        bcs .e
        sta UNLIST
        lbsr cgetb
        bcs .e
        sta UNLIST+1
.b:     lbsr cgetb
        bcs .e
        sta ,x+
        tfr x,d
        lbsr chkmem
        bra .b
.e:     clr ,x
        clr 1,x
        lbsr fclos1
        lbra relink
.bm:    clr ,x
        clr 1,x
        lbra bfmcl

; The ascii lines of the file into the program
mergea: ldx #LBUF
.c:     lbsr cgetb
        bcs .end
        cmpa #0Ah
        beq .c
        cmpa #1Ah
        beq .end
        cmpa #0Dh
        beq .ln
        cmpx #LBUF+250
        bhs .c
        sta ,x+
        bra .c
.end:   cmpx #LBUF
        beq .r
        bsr .ln1
.r:     rts
.ln:    bsr .ln1
        bra mergea
.ln1:   clr ,x
        ldx #LBUF
.sp:    lda ,x
        cmpa #' '
        bne .ns
        leax 1,x
        bra .sp
.ns:    tsta
        beq .r
        lbsr isdigit
        bcc .num
        lbsr fclos1
        ldb #56                 ; Direct Statement In File
        lbra error
.num:   lbsr linum
        std TMP3
.sp2:   lda ,x
        cmpa #' '
        bne .tk
        leax 1,x
        bra .sp2
.tk:    ldu #KBUF
        lbsr crunch
        ldd TMP3
        lbra inslnx

; MERGE "name"[, R]: an ascii program's lines join the program
s_merge:
        lbsr getfnm
        lbsr getr
        lbsr endchk
        clr CURFN
        lda #1
        lbsr fopen
        lda FTYPE
        bne .bad
        tst FASCII
        beq .bad
        bsr mergea
        lbsr fclos1
        lbsr clrvar
        tst RFLAG
        lbne runprg
        lbra ready
.bad:   lbsr fclos1
        ldb #51
        lbra error

        org auto
; RUN "name"[, R]: without R the files are closed
runfile:
        lbsr getfnm
        lbsr getr
        lbsr datskp
        tst RFLAG
        bne .k
        lbsr fclose
.k:     lbsr loadpg
        lbsr clrvar
        lbra runprg

        org auto
; CHAIN [MERGE] "name"[, [line][, ALL][, DELETE range]] (grammar manual p.25): the
; program is replaced (MERGE: the file's lines, ascii or binary, join it, after
; DELETE's lines go, if there are any in its range: THE LOST WORLD's MAIN deletes
; 11000- before it has them) and run from the line (an expression) or its start.
; MERGE's file is opened before anything changes: without it, ON ERROR finds the
; program and the variables as they were. With ALL
; the variables and arrays stay: the strings in the old text are copied to the
; string space first and the DEF FNs go (they are in the text). Without ALL they
; are cleared (no COMMON in V3.0). Without MERGE the files are closed and the DEF
; types reset. The FOR / GOSUB frames go. While the program is loaded the
; variables wait at the top, under TOPSTK, and the stack below them.
CHF     equ TEMPST          ; +0 flags (1 MERGE, 2 ALL, 4 DELETE), +1 the line,
                            ; +3 / +5 DELETE's range, +7 the variables' size,
                            ; +9 the arrays' offset, +11 where they wait, +13 CC
s_chain:
        leas -7,s               ; the flags, the line, the range, as CHF
        clr ,s
        clr 1,s
        clr 2,s
        cmpa #TK_MERGE
        bne .nm
        inc ,s
        lbsr chrget
.nm:    lbsr getfnm
        lbsr chrgot
        cmpa #','
        bne .go
        lbsr chrget
        beq .go
        cmpa #','
        beq .opt
        lbsr frmadr
        std 1,s
.opt:   lbsr chrgot
        cmpa #','
        bne .go
        lbsr chrget
        cmpa #','
        beq .opt
        cmpa #TK_DEL
        beq .del
        ldx #.alw               ; ALL
.al:    anda #0DFh
        cmpa ,x+
        lbne snerr
        lbsr chrget
        cmpx #.alw+3
        blo .al
        lda ,s
        ora #2
        sta ,s
        bra .opt
.del:   lbsr chrget
        lbsr lrange
        ldd WRK2
        std 3,s
        ldd WRK2+2
        std 5,s
        lda ,s
        ora #4
        sta ,s
        bra .opt
.alw:   fcc "ALL"
.go:    lbsr endchk
        lda ,s
        lsra
        bcc .nf
        lbsr opnbas
.nf:    ldx #CHF
        ldb #7
.cf:    lda ,s+
        sta ,x+
        decb
        bne .cf
        clra
        clrb
        std CHF+7
        std CHF+9
        lda CHF
        bita #2
        bne .al2
        lbsr chcom              ; without ALL only COMMON's go
.al2:   lbsr chstr
        ldd ARYEND
        subd VARTAB
        std CHF+7
        ldd ARYTAB
        subd VARTAB
        std CHF+9
.nv:    ldd TOPSTK              ; the variables up (no stack: it is there)
        subd CHF+7
        std CHF+11
        tfr cc,a
        sta CHF+13
        orcc #50h
        ldx ARYEND
        ldu TOPSTK
        ldy CHF+7
        beq .up
.u:     lda ,-x
        sta ,-u
        leay -1,y
        bne .u
.up:    lds CHF+11
        lda CHF+13
        tfr a,cc
        lda CHF
        lsra
        bcs .mrg
        lbsr fclose
        lbsr loadpg
        bra .back
.mrg:   ldd VARTAB
        std ARYTAB
        std ARYEND
        lda CHF
        bita #4
        beq .md
        ldd CHF+3               ; DELETE as the command
        std WRK2
        ldd CHF+5
        std WRK2+2
        lbsr delrng
.md:    lbsr chmrg
.back:  orcc #50h               ; the variables down after the text
        ldx CHF+11
        ldu VARTAB
        ldy CHF+7
        beq .dn
.d:     lda ,x+
        sta ,u+
        leay -1,y
        bne .d
.dn:    lds TOPSTK
        lda CHF+13
        tfr a,cc
        ldd VARTAB
        addd CHF+9
        std ARYTAB
        ldd VARTAB
        addd CHF+7
        std ARYEND
        addd #STKBUF
        lbcs omerr
        cmpd TOPSTK
        lbhi omerr
        lda CHF+7               ; no variables: the strings go too
        ora CHF+8
        bne .ks
        ldd MEMTOP
        std FRETOP
.ks:    lbsr trapof
        lbsr vcclr
        lda CHF
        lsra
        bcs .kt                 ; MERGE: the types stay
        ldx #DEFTBL
        lda #4
.t:     sta ,x+
        cmpx #DEFTBL+26
        blo .t
.kt:    clra
        clrb
        std ONERR
        std OLDTXT
        std DATLIN
        sta INERR
        ldd TXTTAB
        subd #1
        std DATPTR
        ldx #TEMPST
        stx TEMPPT
        ldd CHF+1
        beq .st
        lbsr fndlin
        lbcc ulerr
        lbra golin
.st:    lbra runprg

        org auto
; The BASIC program FNAME opened as file 0 (Bad File Mode if it is not one)
opnbas: lbsr fopenr
        lda FTYPE
        bne bfmcl
        rts
; Bad File Mode, the file closed
bfmcl:  lbsr fclos1
        ldb #51
        lbra error

        org auto
; CHAIN MERGE's file (opnbas) joined: an ascii one's lines go in by number, a binary one's at the end
chmrg:  tst FASCII
        beq .bin
        lbsr mergea
        lbra fclos1
.bin:   ldx VARTAB
        leax -2,x
        lbra ldbin

        org auto
; LOADM ["name"][, offset][, R]
loadm:  lbsr chrget
        lbsr getfnm
        clra
        clrb
        std WRK2
        clr RFLAG
        lbsr chrgot
        beq .go
        ldb #','
        lbsr synchr
        cmpa #'R'
        beq .r
        cmpa #','
        beq .c2
        lbsr frmadr
        std WRK2
.c2:    lbsr chrgot
        beq .go
        ldb #','
        lbsr synchr
        cmpa #'R'
        lbne snerr
.r:     lbsr chrget
        lda #1
        sta RFLAG
.go:    lbsr endchk
        bsr ldmac
        lbra nxtstt

; Load machine code: the file FNAME on FDRV, WRK2 added to its addresses; with
; RFLAG it is run
ldmac:  lbsr fopenr
        lda FTYPE
        cmpa #2
        lbne bfmcl
.seg:   lbsr fgetc
        cmpa #0FFh
        beq .ex
        bsr .wd                 ; the length
        std TMP3
        bsr .wd                 ; the address
        addd WRK2
        tfr d,x
.d:     ldd TMP3
        beq .seg
        subd #1
        std TMP3
        lbsr fgetc
        sta ,x+
        bra .d
.ex:    bsr .wd
        bsr .wd                 ; the start
        addd WRK2
        std EXECAD
        lbsr fclos1
        tst RFLAG
        beq .n
        jsr [EXECAD]
        clra
        tfr a,dp
.n:     rts
.wd:    lbsr fgetc
        pshs a
        lbsr fgetc
        tfr a,b
        puls a,pc

; Load (CF77h), as documented: LDMFLG 0 machine code (LDMOFS added to its
; addresses; this returns), else a BASIC program (to the command level);
; RUNFLG 3 runs it. The name FNAME (FNLEN) on device FDEV.
dload:  lda FDEV
        sta FDRV
        clr RFLAG
        lda RUNFLG
        cmpa #3
        bne .f
        inc RFLAG
.f:     tst LDMFLG
        bne .bas
        ldd LDMOFS
        std WRK2
        bra ldmac
.bas:   lbsr loadpg
        lbsr clrvar
        tst RFLAG
        lbne runprg
        lbra ready

; ---------------------------------------------------------------- MON
        org auto
; MON: the machine code monitor. "*" asks for M [address] (change the memory),
; D [address] (64 bytes), G [address] (run it; its RTS comes back here), R (the
; registers, changed as with M). BREAK, CTRL-C or CTRL-X goes back to BASIC.
mon:    lbsr endchk
        pshs u,y,x,dp,b,a,cc    ; the registers to start with
        ldx #MREG
        ldb #10
.c:     lda ,s+
        sta ,x+
        decb
        bne .c
        ldd #mon
        std ,x
mloop:  lbsr crdo2
        ldx #.ast
        ldb #1
        bsr mgetl
.sp:    lda ,x+
        beq mloop
        cmpa #' '
        beq .sp
        anda #0DFh
        cmpa #'M'
        lbeq mmod
        cmpa #'D'
        lbeq mdump
        cmpa #'G'
        lbeq mgo
        cmpa #'R'
        lbeq mreg
        bra mloop
.ast:   fcc "*"

; A line after the prompt at X (B bytes) -> X = LBUF; BREAK and the like end MON
mgetl:  pshs b
        lbsr getln
        cmpa #1
        lbeq ready
        lbsr getdrop
        ldx #LBUF
        puls b                  ; the line has the prompt in front
.sk:    tst ,x
        beq .k
        leax 1,x
        decb
        bne .sk
.k:     pshs x
.c:     lda ,x+
        beq .r
        cmpa #03h
        lbeq ready
        cmpa #18h
        lbeq ready
        bra .c
.r:     puls x,pc

        org auto
; Up to 4 hex digits at X (spaces first) -> D, X after them; carry set if none
mhex:   clra
        clrb
        pshs d
        pshs a                  ; the digits
.sp:    lda ,x
        cmpa #' '
        bne .l
        leax 1,x
        bra .sp
.l:     lda ,x
        cmpa #'a'
        blo .u
        suba #20h
.u:     suba #'0'
        bcs .e
        cmpa #9
        bls .d
        suba #7
        cmpa #10
        blo .e
        cmpa #15
        bhi .e
.d:     pshs a
        ldd 2,s
        aslb
        rola
        aslb
        rola
        aslb
        rola
        aslb
        rola
        orb ,s+
        std 1,s
        inc ,s
        leax 1,x
        bra .l
.e:     puls a
        tsta
        puls d
        bne .ok
        orcc #01h
        rts
.ok:    andcc #0FEh
        rts

; M [address]: "aaaa dd-" and the new value, RETURN keeps it, else back to "*"
mmod:   bsr mhex
        bcs .l
        std MADR
.l:     ldu #FBUF
        ldd MADR
        lbsr mh4u
        lda #' '
        sta ,u+
        lda [MADR]
        lbsr mh2u
        bsr mprm
        lda ,x
        beq .n
        bsr mhex
        lbcs mloop
        stb [MADR]
.n:     ldx MADR
        leax 1,x
        stx MADR
        bra .l

; "-" at U, then the line after the prompt at FBUF
mprm:   lda #'-'
        sta ,u+
        tfr u,d
        subd #FBUF
        ldx #FBUF
        lbra mgetl

; R: CC A B DP X Y U PC in turn, each as with M
mreg:   clr MRI
.l:     ldb MRI
        cmpb #8
        lbhs mloop
        ldx #.tab
        lslb
        lslb
        abx
        ldu #FBUF
        ldd ,x
        std ,u++
        lda #' '
        sta ,u+
        ldy #MREG
        ldb 3,x
        leay b,y
        sty MRP
        lda 2,x
        sta MRS
        lda ,y
        bsr mh2u
        dec MRS
        beq .p
        lda 1,y
        bsr mh2u
.p:     bsr mprm
        lda ,x
        beq .n
        lbsr mhex
        lbcs mloop
        ldy MRP
        tst MRS
        beq .b
        std ,y
        bra .n
.b:     stb ,y
.n:     inc MRI
        bra .l
.tab:   fcc "CC"
        fcb 1,0
        fcc "A "
        fcb 1,1
        fcc "B "
        fcb 1,2
        fcc "DP"
        fcb 1,3
        fcc "X "
        fcb 2,4
        fcc "Y "
        fcb 2,6
        fcc "U "
        fcb 2,8
        fcc "PC"
        fcb 2,10

; D at U as 4 hex digits / A as 2
mh4u:   pshs b
        bsr mh2u
        puls a
mh2u:   pshs a
        lsra
        lsra
        lsra
        lsra
        bsr .n
        puls a
        anda #0Fh
.n:     adda #'0'
        cmpa #'9'
        bls .s
        adda #7
.s:     sta ,u+
        rts

; D [address]: 8 lines of 8 bytes
mdump:  lbsr mhex
        bcs .k
        std MDADR
.k:     lda #8
        sta MRI
.l:     ldu #FBUF
        ldd MDADR
        bsr mh4u
        ldx MDADR
        ldb #8
.b:     lda #' '
        sta ,u+
        lda ,x+
        bsr mh2u
        decb
        bne .b
        stx MDADR
        clr ,u
        ldx #FBUF
        lbsr strout0
        lbsr crdo
        dec MRI
        bne .l
        lbra mloop

        org auto
; G [address]: the registers loaded, to PC; an RTS comes back with them
mgo:    lbsr mhex
        bcs .r
        std MREG+10
.r:     ldx #mret
        pshs x
        ldd MREG+10
        pshs d
        ldd MREG+8
        pshs d
        ldd MREG+6
        pshs d
        ldd MREG+4
        pshs d
        lda MREG+3
        pshs a
        ldd MREG+1
        pshs d
        lda MREG
        ora #80h                ; (all of them)
        pshs a
        rti
mret:   pshs u,y,x,dp,b,a,cc
        ldx #MREG
        ldb #10
.c:     lda ,s+
        sta ,x+
        decb
        bne .c
        clra
        tfr a,dp
        lbra mloop

; ---------------------------------------------------------------- the clock
        org auto
; FM-7-COMPAT has a clock (an RP5C01 at FD60h/FD61h: not on a real FM-7, where
; DATE$ and TIME$ start at 0). Carry set if there is none; block 0 selected.
rtcchk: pshs d
        ldd #0D08h              ; MODE: block 0 (the time), the timer on
        sta RTCA
        stb RTCD
        lda RTCD                ; read back: F8h (not 00h / FFh from nothing)
        cmpa #0F8h
        bne .no
        andcc #0FEh
        puls d,pc
.no:    orcc #01h
        puls d,pc

; Register B -> A (0-15)
rtcrd:  stb RTCA
        lda RTCD
        anda #0Fh
        rts

; The date (02FAh) from the clock
rtcdat: pshs d,x,u
        bsr rtcchk
        bcs .r
        ldu #02FAh
        ldx #rtcdr
        ldb #6
.d:     pshs b
        ldb ,x+
        bsr rtcrd
        sta ,u+
        puls b
        decb
        bne .d
        ldb #80                 ; its year counts from 1980
        bsr rtcyr
.r:     puls d,x,u,pc

; The year at 02FAh (two digits) + B, kept below 100
rtcyr:  lda 02FAh
        pshs b
        ldb #10
        mul
        addb 02FBh
        addb ,s+
        cmpb #100
        blo .s
        subb #100
.s:     lda #0FFh
.dv:    inca
        subb #10
        bcc .dv
        addb #10
        sta 02FAh
        stb 02FBh
        rts

; The date and the sub system's clock from the clock (at the start)
rtcget: bsr rtcdat
        bsr rtcchk
        bcs .r
        ldx #rtctr
        ldu #SUBBUF+5
        ldb #3
.t:     pshs b
        ldb ,x+                 ; tens
        bsr rtcrd
        ldb #10
        mul
        pshs b
        ldb ,x+                 ; units
        bsr rtcrd
        adda ,s+
        sta ,u+
        puls b
        decb
        bne .t
        clr ,u
        ldd #3D02h              ; SETIME: T1
        std SUBBUF+2
        ldb #9
        lbsr subcmd
.r:     rts

        org auto
; The time at SUBBUF+5 (h, m, s) to the clock
rtcpt:  lbsr rtcchk
        bcs .r
        ldx #rtctr
        ldu #SUBBUF+5
        ldb #3
.t:     pshs b
        lda ,u+
        ldb #0FFh               ; A / 10
.dv:    incb
        suba #10
        bcc .dv
        adda #10
        pshs a
        lda ,x+
        sta RTCA
        stb RTCD
        puls b
        lda ,x+
        sta RTCA
        stb RTCD
        puls b
        decb
        bne .t
.r:     rts

; The date (02FAh) to the clock
rtcpd:  lbsr rtcchk
        bcs .r
        ldb #20                 ; (the year from 1980)
        lbsr rtcyr
        ldx #rtcdr
        ldu #02FAh
        ldb #6
.d:     lda ,x+
        sta RTCA
        lda ,u+
        sta RTCD
        decb
        bne .d
        ldb #80
        lbsr rtcyr
.r:     rts

rtcdr:  fcb 0Ch, 0Bh, 0Ah, 09h, 08h, 07h        ; year, month, day (tens, units)
rtctr:  fcb 05h, 04h, 03h, 02h, 01h, 00h        ; hour, minute, second

; ---------------------------------------------------------------- kanji
        org auto
; PRINT@ [(x, y),] kanji code[{, | ;}[kanji code]]...: the kanji (JIS codes)
; from the kanji ROM, 16 x 16 dots each at the graphic position (x, y) on, in
; the foreground colour, 40 to a line. Without "," or ";" at the end the next
; PRINT@ starts at the left of the next line.
prkanj: lbsr chrget
        cmpa #'('
        bne .l
        lbsr getxy
        ldd GX
        std KJX
        ldd GY
        std KJY
        ldb #','
        lbsr synchr
.l:     lbsr frmint
        bsr kjput
        lbsr chrgot
        beq .nl
        cmpa #','
        beq .s
        cmpa #';'
        lbne snerr
.s:     lbsr chrget
        bne .l
        lbra nxtstt
.nl:    clra
        clrb
        std KJX
        ldd KJY
        addd #16
        std KJY
        lbra nxtstt

; The kanji D at (KJX, KJY): its cell cleared to the background, then its dots
kjput:  std FBUF+4
        ldd KJX                 ; past the right edge: the next line
        cmpd #624
        ble .x
        clra
        clrb
        std KJX
        ldd KJY
        addd #16
        std KJY
.x:     lda #15h                ; LINE, a filled box: the background
        sta LBUF+2
        lda BACKCOL
        sta LBUF+3
        clr LBUF+4
        bsr kjbox
        lda #2
        sta LBUF+13
        ldb #14
        lbsr gcmd
        ldd #LBUF+14            ; the pattern (KANJIR) as PGBLK1's data
        std FBUF+2
        pshs y
        ldx #FBUF
        lbsr bikanj
        puls y
        lda #1Ch                ; PGBLK1: the dots
        sta LBUF+2
        bsr kjbox
        lda FORECOL
        sta LBUF+11
        clr LBUF+12
        lda #32
        sta LBUF+13
        ldb #46
        lbsr gcmd
        ldd KJX
        addd #16
        std KJX
        rts
; The cell to LBUF+5 (LINE) and LBUF+3 (PGBLK1): LBUF+3 / +4 kept for LINE
kjbox:  ldd KJX
        std LBUF+5
        addd #15
        std LBUF+9
        ldd KJY
        std LBUF+7
        addd #15
        std LBUF+11
        lda LBUF+2
        cmpa #15h
        beq .r
        ldd LBUF+5
        std LBUF+3
        ldd LBUF+7
        std LBUF+5
        ldd LBUF+9
        std LBUF+7
        ldd LBUF+11
        std LBUF+9
.r:     rts

        org auto
; CHAIN without ALL: the variables and arrays a COMMON statement of the program
; names are marked (bit 7 of their names' first characters) for chstr
chcom:  ldx TXTTAB
.ln:    ldd ,x
        beq .r
        leax 4,x
.st:    stx TP
        lbsr chrgot
        cmpa #TK_COM
        bne .sk
        ldy TP                  ; MON right after it
        lda 1,y
        cmpa #TK_MON
        bne .sk
        lbsr chrget
        lbsr chcl
.sk:    lbsr datskp
        ldx TP
        lda ,x+
        bne .st
        bra .ln
.r:     rts

        org auto
; COMMON's list at TP (at MON): its names marked
chcl:   lbsr chrget
.it:    lbsr getnam
        lbsr chrgot
        cmpa #'('
        beq .ar
        lbsr vfind
        bcs .nx
.mk:    lda 2,y
        ora #80h
        sta 2,y
.nx:    lbsr chrgot
        cmpa #','
        bne .r
        lbsr chrget
        bra .it
.ar:    lbsr chrget
        ldb #')'
        lbsr synchr
        lbsr chafnd
        tfr x,y
        bra .mk
.r:     rts

        org auto
; X = the array NAME (VALTYP), Illegal Function Call if there is none
chafnd: ldx ARYTAB
.f:     cmpx ARYEND
        lbhs fcerr
        lbsr chnxt
        pshs u
        ldd ,x
        cmpa VALTYP
        bne .n
        cmpb NAMLEN
        bne .n
        leay 2,x
        ldu #NAME
.c:     lda ,y+
        anda #7Fh               ; (named twice)
        cmpa ,u+
        bne .n
        decb
        bne .c
        puls u,pc
.n:     puls x
        bra .f

        org auto
; CHAIN: the strings of the variables and arrays that are in the program text
; copied to the string space; the DEF FNs dropped, and without ALL the ones
; chcom did not mark (the marks go)
chstr:  ldx VARTAB
.l:     cmpx ARYEND
        bhs .r
        lbsr chnxt
        pshs u
        lda 2,x                 ; marked: it stays, the mark goes
        bmi .km
        lda CHF                 ; else it goes unless ALL
        bita #2
        beq .dl
        bra .ky
.km:    anda #7Fh
        sta 2,x
.ky:    lda ,x
        bmi .dl
        cmpa #3
        bne .nx
        ldb 1,x
        leax 2,x
        abx
        cmpx ARYTAB
        bhs .as
        lbsr chcp
        bra .nx
.as:    leax 2,x
        ldb ,x+                 ; the elements
        lslb
        abx
.ae:    cmpx ,s
        bhs .nx
        lbsr chcp
        leax 3,x
        bra .ae
.nx:    puls x
        bra .l
.dl:    tfr x,u                 ; the entry goes
        puls x
        lbsr chdl
        bra .l
.r:     rts

        org auto
; U = the entry after the variable or array at X. D lost.
chnxt:  ldd ,x
        leau 2,x
        leau b,u
        cmpx ARYTAB
        bhs .a
        lbsr vsize
        leau b,u
        rts
.a:     ldd ,u++
        leau d,u
        rts

        org auto
; The entry from U to X goes, the variables and arrays after it down: X = U
chdl:   pshs u
        tfr x,d
        subd ,s                 ; its length
        pshs d
        cmpu ARYTAB
        bhs .a
        ldd ARYTAB
        subd ,s
        std ARYTAB
.a:     ldd ARYEND
        subd ,s++
        std ARYEND
        subd ,s                 ; what follows it
        ldu ,s
        lbsr bmove
        puls x,pc

        org auto
; The string descriptor at X: its string copied to the string space if it is in
; the program text. A, X kept.
chcp:   pshs a,x
        ldb ,x
        beq .cr
        ldd 1,x
        cmpd TXTTAB
        blo .cr
        cmpd VARTAB
        bhs .cr
        ldb ,x
        lbsr stralc             ; X: its place (B kept)
        ldu 1,s
        ldy 1,u
        stx 1,u
.c:     lda ,y+
        sta ,x+
        decb
        bne .c
.cr:    puls a,x,pc

        org auto
; LOAD? ["[CAS0:]name"]: the file's blocks read through, their checksums checked
; (Device I/O Error), nothing kept; no name: the first file
loadq:  lbsr chrget
        lbsr getfnm
        lbsr endchk
        ldb #02h                ; always the cassette (DISK mode too)
        stb FDRV
        clr CURFN
        lda #1
        lbsr fopen
.l:     lbsr cgetb
        bcc .l
        lbsr fclos1
        lbra ready
