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
gcmd:   lbsr outfl
        clr LBUF
        clr LBUF+1
        ldu #LBUF
        lbsr subsnd
        lbra subrcv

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
        clr ,x
        ldb #11
        lbsr subcmd
        clr COLPOS
        lda #1
        sta COLCHG
        rts

; Clear the screen (DA8Bh)
scrcls: lda #02h
        sta SUBBUF+2
        clr SUBBUF+3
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

; Not in this ROM: the palette (C80Ah), the memory page (EB77h), the clock
; setting (E2E9h)
palset:
mpage:
clkset: rts

; The clock (E350h): X = hours, minutes, seconds
clkget: lda #3Eh
        sta SUBBUF+2
        ldb #3
        lbsr subcmd
        ldx #SUBBUF+5
        rts

; CLS
s_cls:  lbsr scrcls
        lbra nxtstt

; LOCATE x, y[, cursor]
s_locate:
        lbsr frmbyt
        cmpb WIDTH
        lbhs fcerr
        pshs b
        ldb #','
        lbsr synchr
        lbsr frmbyt
        cmpb LINES
        lbhs fcerr
        puls a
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

; COLOR [foreground][, background]
s_color:
        cmpa #','
        beq .bk
        lbsr frmbyt
        cmpb #7
        lbhi fcerr
        stb FORECOL
        lda #1
        sta COLCHG
        lbsr chrgot
        lbeq nxtstt
.bk:    ldb #','
        lbsr synchr
        lbsr frmbyt
        cmpb #7
        lbhi fcerr
        stb BACKCOL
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
        lbsr endchk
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
        lbra nxtstt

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

; KEY n, string: PF key n
s_key:  lbsr frmbyt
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
        lbsr gcmd
        lbra nxtstt

; ---------------------------------------------------------------- graphics
        org auto
; PSET (x, y)[, colour[, function]] / PRESET (x, y)[, colour]
s_pset: clrb
        bra pset0
s_preset:
        ldb #1
pset0:  stb LBUF+9
        lbsr getxy
        lda FORECOL
        sta LBUF+8
        lbsr nxtarg
        bcs .f
        stb LBUF+8
.f:     lbsr fnarg
        bcs .go
        stb LBUF+9
.go:    ldd GX
        std LBUF+4
        std LINEX
        ldd GY
        std LBUF+6
        std LINEY
        ldd #1701h              ; POINT, one
        std LBUF+2
        ldb #10
        lbsr gcmd
        lbra nxtstt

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
        lbsr frmbyt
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
        sta LBUF+2
        ldb #14
        lbsr gcmd
        lbra nxtstt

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
        lbsr gcmd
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
        lbsr gcmd
        lbra nxtstt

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
        lbsr gcmd
.r:     lbra nxtstt

; CIRCLE (x, y), r[, colour[, ratio[, start[, end[, F | N[, function]]]]]]
; (start, end and F / N are read but not drawn: a whole ellipse)
; WRK: +0 x, +2 y, +4 d, +6 r, +8 colour, +9 points waiting, +10 the x scale,
; +12 the y scale (8.8; 256: none), +14 the function
s_circle:
        lbsr getxy
        ldb #','
        lbsr synchr
        lbsr frmint
        tsta
        lbmi fcerr
        std WRK+6
        lda FORECOL
        sta WRK+8
        clr WRK+14
        ldd #256
        std WRK+10
        std WRK+12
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
        bra .skip
.gt:    std TMP2                ; taller: x scaled by 256 / ratio
        ldd #0FFFFh
        std TMP1
        lbsr udiv16
        ldd TMP1
        std WRK+10
.skip:  lbsr nxtarg             ; the start and the end
        lbsr nxtarg
        lbsr chrgot             ; F or N
        beq .go
        cmpa #','
        lbne snerr
        lbsr chrget
        beq .go
        cmpa #','
        beq .fn
        lbsr upcase
        cmpa #'F'
        beq .fn1
        cmpa #'N'
        lbne snerr
.fn1:   lbsr chrget
.fn:    lbsr fnarg              ; the function
        bcs .go
        stb WRK+14
.go:    clr WRK+9
        clra
        clrb
        std WRK                 ; x = 0, y = r, d = 1 - r
        ldd WRK+6
        std WRK+2
        ldd #1
        subd WRK+6
        std WRK+4
.lp:    ldd WRK
        cmpd WRK+2
        bgt .end
        ldd WRK
        ldx WRK+2
        bsr plot4
        ldd WRK                 ; (at 45 degrees they are the same points)
        cmpd WRK+2
        beq .np
        ldd WRK+2
        ldx WRK
        bsr plot4
.np:    ldd WRK+4
        bpl .dp
        ldd WRK                 ; d += 2x + 3
        lslb
        rola
        addd #3
        addd WRK+4
        std WRK+4
        bra .nx
.dp:    ldd WRK                 ; d += 2(x - y) + 5, y - 1
        subd WRK+2
        lslb
        rola
        addd #5
        addd WRK+4
        std WRK+4
        ldd WRK+2
        subd #1
        std WRK+2
.nx:    ldd WRK
        addd #1
        std WRK
        bra .lp
.end:   lbsr ptflush
        lbra nxtstt

; The four points (GX +- D, GY +- X), scaled; each once (XOR)
plot4:  pshs x
        ldx WRK+10
        bsr scal
        std TMP3
        puls d
        ldx WRK+12
        bsr scal
        std TMP4
        ldd GY
        addd TMP4
        bsr .two
        ldd TMP4
        beq .r
        ldd GY
        subd TMP4
.two:   tfr d,x                 ; (GX +- TMP3, X)
        ldd GX
        addd TMP3
        pshs x
        bsr ptadd
        puls x
        ldd TMP3
        beq .r
        ldd GX
        subd TMP3
        bra ptadd
.r:     rts

; D * X / 256 (X < 256; else D)
scal:   cmpx #256
        bhs .r
        pshs x,d
        lda 1,s
        ldb 3,s
        mul
        sta TMP5
        lda ,s
        ldb 3,s
        mul
        addb TMP5
        adca #0
        leas 4,s
.r:     rts

; The point (D, X) to the POINT command at LBUF (sent at 20)
ptadd:  pshs d,x
        ldb WRK+9
        lda #6
        mul
        ldu #LBUF+4
        leau d,u
        puls d,x
        std ,u
        stx 2,u
        lda WRK+8
        sta 4,u
        lda WRK+14
        sta 5,u
        inc WRK+9
        lda WRK+9
        cmpa #20
        blo ptret
; Send the points waiting
ptflush:
        ldb WRK+9
        beq ptret
        stb LBUF+3
        lda #17h
        sta LBUF+2
        lda #6
        mul
        addb #4
        lbsr gcmd
        clr WRK+9
ptret:  rts

; POINT(x, y): the dot's colour (-1 off the screen), read through the sub
; system's TEST command (copies of the three planes' bytes to its shared RAM)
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
.c:     clrb
        bita SUBBUF+72h         ; green, red, blue
        beq .g
        orb #4
.g:     bita SUBBUF+71h
        beq .r
        orb #2
.r:     bita SUBBUF+70h
        beq .e
        orb #1
.e:     clra
        lbra givd
.off:   ldd #0FFFFh
        lbra givd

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

; PLAY [a][, [b][, c]]: the MML strings on the PSG's three channels together.
; A channel (12 bytes at FBUF): +0 the next character, +2 how many are left,
; +3 octave, +4 length, +5 volume, +6 ticks left, +9 playing, +10 the string.
; A tick is 1/48 of a quarter note.
PTEMPO  equ WRK             ; ticks' delay count (2)
s_play: ldu #FBUF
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
        lbsr psgini
        lda #7
        ldb #0B8h               ; the three tones
        lbsr psgset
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
.f0:    lbra nxtstt

; The tempo B (quarter notes a minute): the delay count of a tick (40 cycles a turn)
ptempo: clra
        std TMP2
        ldd #62500
        std TMP1
        lbsr udiv16
        ldd TMP1
        std PTEMPO
        rts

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
        bne .up
        lbsr mmlnum
        lbcs fcerr
        cmpb #15
        lbhi fcerr
        stb 5,u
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
        ldb 5,u
.vol:   lda TMP5
        adda #8
        lbra psgset
.end:   clr 9,u
        clrb
        bra .vol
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
; ... back one
mmlbk:  ldx ,u
        leax -1,x
        stx ,u
        inc 2,u
        rts

; A number in channel U's string -> B (carry set if there is none)
mmlnum: clr CNT1
        clrb
.l:     tst 2,u
        beq .e
        ldx ,u
        lda ,x
        suba #'0'
        blo .e
        cmpa #9
        bhi .e
        leax 1,x
        stx ,u
        dec 2,u
        pshs a
        lda #10
        mul
        addb ,s+
        inc CNT1
        bra .l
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
; No printer in this ROM: LPT0 is not available
lpopen: ldb #60                 ; D9A7h: Device Unavailable
        lbra error
lpout1:                         ; D617h
lpcrlf: rts                     ; D64Ah

; Line input (D807h, D7F7h): the screen editor's line into LBUF
linin1:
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

; A field of the file to LBUF (INPUT #): spaces and line ends before it are
; skipped; it ends at "," or the line's end ("..." may hold them), a number's
; at a space too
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
        cmpa #0Dh
        beq .end
        bra .t
.raw:   cmpa #','
        beq .end
        cmpa #0Dh
        beq .end
        cmpa #1Ah               ; the end of a disk file's text
        beq .end
        cmpa #' '               ; a space ends a number
        bne .rs
        ldb LETTYP
        cmpb #3
        bne .end
.rs:    bsr .st
        lbsr cgetb
        bcs .end
        bra .raw
.end:   clr ,x
        cmpa #0Dh
        beq skiplf
        rts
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

; Find the header of FNAME (any file if FNLEN is 0) and open it for input
fsrch:  tst FILEMOD
        beq .s
        ldb #52
        lbra error
.s:     lbsr motron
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
        bne .l
        decb
        bne .c
.f:     lbsr motrof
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
.new:   lbsr getfn2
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
        ldx #.wout
        bsr kword
        lda #2
        bra .as
.app:   ldx #.wapp
        bsr kword
        lda #3
.as:    pshs a
        ldx #.was
        bsr kword
        lbsr chrgot
        cmpa #'#'
        bne .n2
        lbsr chrget
.n2:    lbsr frmbyt
        pshs b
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
.wout:  fcc "OUTPUT"
        fcb 0
.wapp:  fcc "APPEND"
        fcb 0
.was:   fcc "AS"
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

; Load a BASIC program (CF77h): the file FNAME, binary or ascii, in place of the
; program there
loadpg: clr CURFN
        lda #1
        lbsr fopen
        lda FTYPE
        beq .ok
        lbsr fclos1
        ldb #51                 ; Bad File Mode
        lbra error
.ok:    ldx TXTTAB              ; the old program goes
        clr ,x
        clr 1,x
        leax 2,x
        stx VARTAB
        stx ARYTAB
        stx ARYEND
        clr AUTOF
        clr PROTECT
        tst FASCII
        bne .asc
        ldx TXTTAB
        lbsr cgetb              ; FFh (FEh: protected, not read here)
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
        lbsr fclos1
        ldb #51                 ; Bad File Mode
        lbra error
.asc:   bsr mergea
        lbra fclos1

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
ldmac:  clr CURFN
        lda #1
        lbsr fopen
        lda FTYPE
        cmpa #2
        beq .seg
        lbsr fclos1
        ldb #51
        lbra error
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
