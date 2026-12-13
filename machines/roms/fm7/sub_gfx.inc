; FM-7 sub system ROM: graphics (included by subsys_c.asm).
;
; 640 x 200 dots, VRAM planes blue (0000h), red (4000h), green (8000h), 80 bytes
; a line, the leftmost dot in bit 7. Coordinates are signed words; dots off the
; screen are not drawn. Colour: bit 0 blue, bit 1 red, bit 2 green. Function:
; 0 PSET, 1 PRESET (the background colour), 2 OR, 3 AND, 4 XOR, 5 NOT.

PADR    equ 0D0DEh              ; a dot's line address
PBA     equ 0D0E0h              ; PUT BLOCK: the blue byte the dots go to
PBL     equ 0D0E2h              ;   the blue byte the line starts at
PBS     equ 0D0E4h              ;   a line's first dot, last dot in their bytes (0-7)
PBE     equ 0D0E5h
PBNB0   equ 0D0E6h              ;   bytes a line
PBNB    equ 0D0E7h              ;   bytes left in the line
PBNL    equ 0D0E8h              ;   lines left
PBK     equ 0D0E9h              ;   dots left in the byte
PBCV    equ 0D0EAh              ;   the dots of the byte in the box
PBSH    equ 0D0EBh              ;   the byte's bits past the box
PBD     equ 0D0ECh              ;   the dots so far (low bits)
PBJ     equ 0D0EDh              ;   bits left in the data byte
PBFL    equ 0D0EEh              ;   what puts them in VRAM
PBALN   equ 0D0F0h              ;   0: the lines are whole bytes (a data byte is a VRAM byte)

        org auto
; ---------------------------------------------------------------- dots
; GCOL, GFN -> PLOP
setop:  lda GFN
        cmpa #5
        lbhi errfn
        ldx #PLOP
        lda #1
.l:     clr TMP
        ldb GFN
        cmpb #1
        bne .n1
        clrb                    ; PRESET: PSET with the background colour
        bita BCOL
        bra .z
.n1:    bita GCOL
.z:     beq .n0
        inc TMP
.n0:    lslb
        addb TMP
        ldu #optab
        ldb b,u
        stb ,x+
        lsla
        cmpa #8
        blo .l
        rts
; for each function: the plane's colour bit 0, 1
        org auto
optab:  fcb 0,1, 0,1, 3,1, 0,3, 3,2, 2,2

        org auto
errfn:  lda #40h
        lbra cmderr
        org auto
err41:  lda #41h
        lbra cmderr
        org auto
err42:  lda #42h
        lbra cmderr
        org auto
err43:  lda #43h
        lbra cmderr
        org auto
err3f:  lda #3Fh
        lbra cmderr

; GX1, GY1 -> X = the blue byte, A = the dot's bit; carry set off the screen
        org auto
paddr:  pshs y                  ; GAXCR, GADDR
        ldx GX1
        ldy GY1
        lbsr gaxcr
        bcc .off
        lbsr gaddr
        tfr u,x
        tfr b,a
        andcc #0FEh
        puls y,pc
.off:   comb                    ; carry set
        puls y,pc

; Draw the dot GX1, GY1 as PLOP says.
        org auto
plot:   lbsr paddr
        lbcc hbyte
        rts

; dots A of byte X: B = 0 clear, 1 set, 2 invert, 3 nothing
        org auto
apply:  decb                    ; (B lost)
        bmi .clr
        beq .set
        decb
        bne .r
        tfr a,b
        eorb ,x
        stb ,x
.r:     rts
.set:   tfr a,b
        orb ,x
        stb ,x
        rts
.clr:   tfr a,b
        comb
        andb ,x
        stb ,x
        rts

; The colour of dot GX1, GY1 in A; carry set off the screen.
        org auto
pixcol: lbsr paddr
        bcs .r
        clrb
        bita ,x
        beq .b1
        orb #1
.b1:    bita 4000h,x
        beq .b2
        orb #2
.b2:    bita -8000h,x
        beq .b3
        orb #4
.b3:    tfr b,a
        andcc #0FEh
.r:     rts

        org auto
bit0:   fcb 01h,02h,04h,08h,10h,20h,40h,80h

        org auto
; ---------------------------------------------------------------- lines
; Dots GX1..GX2 of line GY1, a byte at a time (hlinev: through routine U, which
; keeps X and TMP..TMP+6).
hline:  ldu #hbyte
hlinev: stu HBYTV
        ldd GY1
        tsta
        lbne hret
        cmpb #200
        lbhs hret
        ldd GX1
        bpl .c1
        clra
        clrb
.c1:    std TMP
        ldd GX2
        cmpd #639
        ble .c2
        ldd #639
.c2:    std TMP+2
        cmpd TMP
        lblt hret
        ldd TMP
        cmpd #639
        lbgt hret
        lda GY1+1
        ldb #80
        mul
        std PADR
        ldd TMP
        lbsr lsrd3
        stb TMP+6
        addd PADR
        tfr d,x
        ldb TMP+1
        andb #7
        ldu #lmasks
        lda b,u
        sta TMP+4
        ldb TMP+3
        andb #7
        ldu #rmasks
        lda b,u
        sta TMP+5
        ldd TMP+2
        lbsr lsrd3
        subb TMP+6
        stb TMP+6               ; bytes after the first
        bne .multi
        lda TMP+4
        anda TMP+5
        jmp [HBYTV]
.multi: lda TMP+4
        jsr [HBYTV]
        leax 1,x
        dec TMP+6
        beq .last
.mid:   lda #0FFh
        jsr [HBYTV]
        leax 1,x
        dec TMP+6
        bne .mid
.last:  lda TMP+5
        jmp [HBYTV]
; dots A of byte X as PLOP says
        org auto
hbyte:  pshs x
        ldb PLOP
        lbsr apply
        leax 4000h,x
        ldb PLOP+1
        lbsr apply
        leax 4000h,x
        ldb PLOP+2
        lbsr apply
        puls x,pc
        org auto
hret:   rts

        org auto
lmasks: fcb 0FFh,7Fh,3Fh,1Fh,0Fh,07h,03h,01h
        org auto
rmasks: fcb 80h,0C0h,0E0h,0F0h,0F8h,0FCh,0FEh,0FFh

        org auto
; From GX1, GY1 to GX2, GY2 through PLOTV (GX1, GY1 end at GX2, GY2): a dot on
; each X (each Y when the line is longer down), the other coordinate rounded
; (Bresenham's). U: the coordinate stepped each time, Y: the other (GX1 or GY1:
; 4 on is its end, 0Dh its |d| (GDX, GDY), 13h its step (GSX, GSY)). GERR: the
; error, from -(U's |d| / 2) - 1; a step of Y's when it is not below 0.
drawln: ldx #GX1
        bsr .d
        leax 2,x
        bsr .d
        tfr x,y
        leau -2,x
        ldd GDX
        cmpd GDY
        bhs .m
        exg u,y
.m:     ldd 0Dh,u
        lsra
        rorb
        coma
        comb
        std GERR
.l:     pshs u,y
        jsr [PLOTV]
        puls u,y
        ldd ,u
        cmpd 4,u
        beq .r
        addd 13h,u
        std ,u
        ldd GERR
        addd 0Dh,y
        bmi .n
        subd 0Dh,u
        pshs d
        ldd ,y
        addd 13h,y
        std ,y
        puls d
.n:     std GERR
        bra .l
; |end - start| and its sign (1, -1) for the coordinate at X
.d:     ldu #1
        ldd 4,x
        subd ,x
        bpl .p
        coma
        comb
        addd #1
        ldu #-1
.p:     std 0Dh,x
        stu 13h,x
.r:     rts

        org auto
; GX1 <= GX2, GY1 <= GY2
norm:   ldd GX1
        cmpd GX2
        ble .y
        ldx GX2
        std GX2
        stx GX1
.y:     ldd GY1
        cmpd GY2
        ble .r
        ldx GY2
        std GY2
        stx GY1
.r:     rts

; CL, F at SH_DAT, SH_DAT+1 (F up to A); then the four words from X into GX1..GY2
        org auto
colfn:  pshs a
        lda SH_DAT
        anda #7
        sta GCOL
        lda SH_DAT+1
        cmpa ,s+
        lbhi errfn
        sta GFN
        lbra setop
        org auto
corners:
        ldd ,x
        std GX1
        ldd 2,x
        std GY1
        ldd 4,x
        std GX2
        ldd 6,x
        std GY2
        rts

        org auto
; LINE 15: +3 CL, +4 F, +5 X1, +7 Y1, +9 X2, +B Y2, +D B (0 line, 1 box, 2 filled)
line:   lda #4
        lbsr colfn
        ldx #SH_DAT+2
        lbsr corners
        lda SH_DAT+10
        beq .line
        deca
        beq .box
        deca
        lbne bad45
        lbsr norm
.fill:  lbsr hline
        ldd GY1
        cmpd GY2
        beq .r
        addd #1
        std GY1
        bra .fill
.line:  ldx #plot
        stx PLOTV
        lbra drawln
.box:   lbsr norm
        lbsr hline              ; top
        ldd GY1
        cmpd GY2
        beq .r
        pshs d
        ldd GY2                 ; bottom
        std GY1
        lbsr hline
        puls d
.side:  addd #1                 ; the sides between
        cmpd GY2
        bge .r
        std GY1
        pshs d
        lbsr plot
        ldd GX1
        cmpd GX2
        beq .one
        pshs d
        ldd GX2
        std GX1
        lbsr plot
        puls d
        std GX1
.one:   puls d
        bra .side
.r:     rts

        org auto
; CHAIN 16: +3 CL, +4 F, +5 N (2-30), +6 N x (X, Y). F bit 7: where two lines
; meet, their dot is drawn once (each line after the first leaves its first dot
; out); bit 6: the first line leaves it out too (Fake-BASIC's CIRCLE going on from
; its last CHAIN, or closing a whole turn: each dot once with XOR)
chain:  lda SH_DAT+1
        tfr a,b
        andb #0C0h
        pshs b                  ; (an error: mainlp resets the stack)
        anda #3Fh
        sta SH_DAT+1
        lda #4
        lbsr colfn
        lda SH_DAT+2
        cmpa #2
        lblo err41
        cmpa #30
        lbhi err41
        deca
        sta TMP+6
        ldu #SH_DAT+3
        ldd ,u
        std GX1
        ldd 2,u
        std GY1
        ldx #plot
        lda ,s
        bita #40h
        beq .p
        ldx #plot1
.p:     stx PLOTV
.l:     leau 4,u
        ldd ,u
        std GX2
        ldd 2,u
        std GY2
        pshs u
        lbsr drawln
        puls u
        ldx #plot
        tst ,s
        bpl .q
        ldx #plot1
.q:     stx PLOTV
        dec TMP+6
        bne .l
        puls b,pc

; A line's first dot left out: the rest are plotted
plot1:  ldx #plot
        stx PLOTV
        rts

        org auto
; POINT 17: +3 N (1-20), +4 N x (X, Y, CL, F)
point:  lda SH_DAT
        lbeq err41
        cmpa #20
        lbhi err41
        sta TMP+6
        ldu #SH_DAT+1
.l:     ldd ,u
        std GX1
        ldd 2,u
        std GY1
        lda 4,u
        anda #7
        sta GCOL
        lda 5,u
        sta GFN
        pshs u
        lbsr setop
        lbsr plot
        puls u
        leau 6,u
        dec TMP+6
        bne .l
        rts

        org auto
; ---------------------------------------------------------------- PAINT
; PAINT 18: +3 X, +5 Y, +7 paint colour, +8 NC (1-8), +9 the boundary colours.
; The paint colour and the screen's edge are boundaries too.
paint:  lda SH_DAT+5
        lbeq err43
        cmpa #8
        lbhi err43
        sta TMP+6
        lda SH_DAT+4
        anda #7
        sta GCOL
        ldu #bit0
        lda a,u
        sta BMASK
        ldx #SH_DAT+6
.b:     ldb ,x+
        andb #7
        lda b,u
        ora BMASK
        sta BMASK
        dec TMP+6
        bne .b
        clr GFN
        lbsr setop
        ldx #PSTK
        stx SOPTR               ; the seed stack
        ldd SH_DAT
        std GX1
        ldd SH_DAT+2
        std GY1
        lbsr ppush
.loop:  tst ABORT
        bne .done
        ldx SOPTR
        cmpx #PSTK
        beq .done
        lbsr ppop
        lbsr fillable
        bcs .loop
        ldd GX1                 ; the run to the left
        std GX2
.lf:    ldd GX1                 ; (GDX: its last dot to paint)
        std GDX
        beq .lfd
        subd #1
        lbsr fillx
        bcc .lf
.lfd:   ldd GDX                 ; and to the right
        pshs d
        ldd GX2
        std GX1
.rt:    ldd GX1
        std GX2
        cmpd #639
        beq .rtd
        addd #1
        lbsr fillx
        bcc .rt
.rtd:   puls d
        std GX1
        lbsr hline
        ldd GY1                 ; seeds above and below
        pshs d
        subd #1
        bmi .below
        std GY1
        ldb #1                  ; above
        lbsr pscan
.below: puls d
        pshs d
        addd #1
        cmpd #199
        bhi .nx
        std GY1
        ldb #-1                 ; below
        lbsr pscan
.nx:    puls d
        bra .loop
.done:  rts

        org auto
; carry clear if dot GX1, GY1 is to be painted (fillx: GX1 = D first)
fillx:  std GX1
fillable:
        lbsr pixcol
        bcs .r
        ldu #bit0
        lda a,u
        anda BMASK
        beq .r
        orcc #01h
.r:     rts

        org auto
; a seed at the start of every run to paint on line GY1 between GX1 and GX2,
; B: 1 on the line above, -1 below. As F-BASIC's (DEMO1's ball park on Fujitsu's
; machine: its 3rd base is painted, the outfield beyond it not), not on a dot
; whose neighbour to the left (above: to the right) is not to be painted while
; the other one is: through a gap of a dot at a slant, the paint goes only from
; its run's left end down and its right end up.
pscan:  sex
        std GDY
        ldd GX1
        pshs d
        std GDX
        clr GERR
.l:     ldd GDX
        addd GDY
        lbsr fillx
        bcc .ok
        ldd GDX
        subd GDY
        lbsr fillx
        bcc .no
.ok:    ldd GDX
        lbsr fillx
        bcs .no
        tst GERR
        bne .nx
        inc GERR
        lbsr ppush
        bra .nx
.no:    clr GERR
.nx:    ldd GDX
        cmpd GX2
        beq .r
        addd #1
        std GDX
        bra .l
.r:     puls d
        std GX1
        rts

        org auto
ppush:  ldx SOPTR
        cmpx #PSTKE
        bhs .r                  ; full: this seed is lost
        ldd GX1
        std ,x++
        lda GY1+1
        sta ,x+
        stx SOPTR
.r:     rts
        org auto
ppop:   ldx SOPTR
        lda ,-x
        sta GY1+1
        clr GY1
        ldd ,--x
        std GX1
        stx SOPTR
        rts

        org auto
; ---------------------------------------------------------------- SYMBOL
; SYMBOL 19: +3 CL, +4 F, +5 angle (0-3, a quarter turn each, counterclockwise),
; +6 W, +7 H (dots a font dot), +8 X, +A Y, +C N (1-80), +D the string
symbol: lda #5
        lbsr colfn
        lda SH_DAT+9
        lbeq err42
        cmpa #80
        lbhi err42
        lda SH_DAT+3
        lbeq bad45
        lda SH_DAT+4
        lbeq bad45
        lda SH_DAT+2
        cmpa #3
        lbhi bad45
        clr TMP+6               ; the character
        ldd #0
        std GERR                ; where it starts along the text
.ch:    ldx #SH_DAT+10
        ldb TMP+6
        ldb b,x
        lda #8
        mul
        addd #FONT
        std GSY
        clr TMP+5               ; font line
.row:   ldx GSY
        ldb TMP+5
        lda b,x
        sta TMP+4
        clr TMP+3               ; font column
.col:   lsl TMP+4
        bcc .ncol
        lda TMP+3
        ldb SH_DAT+3
        mul
        addd GERR
        std GDX
        lda TMP+5
        ldb SH_DAT+4
        mul
        std GDY
        lbsr sblock
.ncol:  inc TMP+3
        lda TMP+3
        cmpa #8
        blo .col
        inc TMP+5
        lda TMP+5
        cmpa #8
        blo .row
        lda SH_DAT+3
        ldb #8
        mul
        addd GERR
        std GERR
        inc TMP+6
        lda TMP+6
        cmpa SH_DAT+9
        blo .ch
        rts

        org auto
; W x H dots at u = GDX, v = GDY (along / across the text)
sblock: clr TMP+1
.v:     clr TMP
.u:     ldb TMP
        clra
        addd GDX
        std GX2                 ; u
        ldb TMP+1
        clra
        addd GDY
        std GY2                 ; v
        lbsr srot
        lbsr plot
        inc TMP
        lda TMP
        cmpa SH_DAT+3
        blo .u
        inc TMP+1
        lda TMP+1
        cmpa SH_DAT+4
        blo .v
        rts

        org auto
; u, v (GX2, GY2) turned by the angle and moved to X, Y: GX1, GY1
srot:   lda SH_DAT+2
        beq .a0
        deca
        beq .a1
        deca
        beq .a2
        ldd SH_DAT+5            ; 270: x = X - v, y = Y + u
        subd GY2
        std GX1
        ldd SH_DAT+7
        addd GX2
        bra .set
.a2:    ldd SH_DAT+5            ; 180: x = X - u, y = Y - v
        subd GX2
        std GX1
        ldd SH_DAT+7
        subd GY2
        bra .set
.a1:    ldd SH_DAT+5            ; 90: x = X + v, y = Y - u
        addd GY2
        std GX1
        ldd SH_DAT+7
        subd GX2
        bra .set
.a0:    ldd SH_DAT+5            ; x = X + u, y = Y + v
        addd GX2
        std GX1
        ldd SH_DAT+7
        addd GY2
.set:   std GY1
        rts

        org auto
; ---------------------------------------------------------------- CLINE
; CLINE 20: +3 CL, +4 the character, +5 X1, +7 Y1, +9 X2, +B Y2 (character cells,
; words), +D B (0 line, 1 box, 2 filled)
cline:  lda SH_DAT
        anda #7
        sta GCOL
        lda SH_DAT+1
        sta TMP+6
        ldx #SH_DAT+2
        lbsr corners
        ldx #GX1
        lbsr .chk
        lbsr .chk
        ldx #cplot
        stx PLOTV
        lbsr norm
        lda GX1+1
        ldb GY1+1
        std TMP                 ; corners: TMP x1 y1, TMP+2 x2 y2
        lda GX2+1
        ldb GY2+1
        std TMP+2
        lda SH_DAT+10
        bne .nl
        ldx #SH_DAT+2           ; a line: in the order given
        lbsr corners
        lbra drawln
.nl:    deca
        bne .fill
        lda TMP+2               ; box: top, bottom, left, right
        ldb TMP+1
        tfr d,x
        lda TMP
        ldb TMP+1
        bsr .seg
        lda TMP+2
        ldb TMP+3
        tfr d,x
        lda TMP
        ldb TMP+3
        bsr .seg
        lda TMP
        ldb TMP+3
        tfr d,x
        lda TMP
        ldb TMP+1
        bsr .seg
        lda TMP+2
        ldb TMP+3
        tfr d,x
        lda TMP+2
        ldb TMP+1
        bra .seg
.fill:  deca
        lbne bad45
        lda TMP+1
        sta TMP+4               ; the line
.fl:    lda TMP+2
        ldb TMP+4
        tfr d,x
        lda TMP
        ldb TMP+4
        bsr .seg
        lda TMP+4
        cmpa TMP+3
        beq .r
        inc TMP+4
        bra .fl
.r:     rts
; from cell A, B to cell X (high: column, low: line)
.seg:   sta GX1+1
        stb GY1+1
        clr GX1
        clr GY1
        tfr x,d
        sta GX2+1
        stb GY2+1
        clr GX2
        clr GY2
        lbra drawln
; a column word, then a line word, within the screen
.chk:   ldd ,x++
        tsta
        bne .bad
        cmpb NCOL
        bhs .bad
        ldd ,x++
        tsta
        bne .bad
        cmpb NLIN
        bhs .bad
        rts
.bad:   lda #3Dh
        lbra cmderr

; the character TMP+6, attribute GCOL at cell GX1, GY1
        org auto
cplot:  lda GX1+1
        ldb GY1+1
        lbsr caddr
        pshs d
        lda TMP+6
        sta ,x
        lda GCOL
        sta CBSZ,x
        puls d
        lbra drawcell

        org auto
; ---------------------------------------------------------------- boxes of dots
; GX1..GY2 from X, put in order and checked; GDX = the box's left edge, GX1, GY1
; its first dot, GERR = 0 (not past the end)
gbox:   lbsr corners
        lbsr norm
        ldd GX1
        lbmi err3f
        ldd GY1
        lbmi err3f
        ldd GX2
        cmpd #639
        lbgt err3f
        ldd GY2
        cmpd #199
        lbgt err3f
        ldd GX1
        std GDX
        ldd GY1
        std GDY                 ; its top
        clr GERR
        clr XST                 ; plane
        clr XLV
        clr EDMOD
        rts

        org auto
; the box's next dot; GERR set past the end
gnext:  ldd GX1
        cmpd GX2
        beq .nl
        addd #1
        std GX1
        rts
.nl:    ldd GDX
        std GX1
        ldd GY1
        cmpd GY2
        beq .end
        addd #1
        std GY1
        rts
.end:   inc GERR
        rts

        org auto
; GGBLK1 1B: +3 box, +B N (1-8), +C the colours; returns +1 S', +3 B, +4 the
; dots (1: one of the colours), a bit each from bit 7, line after line
ggblk1: lda SH_DAT+8
        lbeq err43
        cmpa #8
        lbhi err43
        sta TMP+6
        clr BMASK
        ldx #SH_DAT+9
        ldu #bit0
.c:     ldb ,x+
        andb #7
        lda b,u
        ora BMASK
        sta BMASK
        dec TMP+6
        bne .c
        ldx #SH_DAT
        lbsr gbox
        ldx #gg1n
ggsend: stx XFFN
        ldx #SH_DAT+1
        ldb #124
        lbra sendout
        org auto
gg1n:   tst GERR
        lbne ggend
        clr TMP+6
        lda #8
        sta TMP+5
.b:     lbsr pixcol
        ldu #bit0
        lda a,u
        anda BMASK
        adda #0FFh              ; carry: one of the colours
        rol TMP+6
        lbsr gnext
        dec TMP+5
        beq ggok
        tst GERR
        beq .b
ggpad:  lsl TMP+6               ; the byte's dots past the box's end are 0
        dec TMP+5
        bne ggpad
ggok:   lda TMP+6
        andcc #0FEh
        rts
        org auto
ggend:  orcc #01h               ; nothing more
        rts

; GGBLK2 1D: +3 box; returns +1 S', +3 B, +4 the blue dots, then the red, then the
; green (each plane from a new byte)
        org auto
ggblk2: ldx #SH_DAT
        lbsr gbox
        ldx #gg2n
        lbra ggsend
        org auto
gg2n:   tst GERR
        beq .go
        lda XST                 ; this plane is done
        cmpa #2
        lbhs ggend
        inc XST
        lbsr restart
.go:    clr TMP+6
        lda #8
        sta TMP+5
.b:     lbsr paddr
        lbsr plane
        anda ,x
        adda #0FFh              ; carry: the dot is set
        rol TMP+6
        lbsr gnext
        dec TMP+5
        lbeq ggok
        tst GERR
        beq .b
        lbra ggpad

        org auto
; X to plane XST
plane:  ldb XST
        beq .r
.l:     leax 4000h,x
        decb
        bne .l
.r:     rts
; the box from its first dot again (and PUT BLOCK's bytes from it)
        org auto
restart:
        ldd GDX
        std GX1
        ldd GDY
        std GY1
        clr GERR
; PUT BLOCK's dots go to VRAM a byte at a time: a dot only goes into a byte in
; a register (pgb); the bytes and the lines are counted (pbput, pbbyte).
; From the box's first dot (GDX, GDY to GX2, GY2), nothing gathered
pbinit: ldx GDX
        ldy GDY
        lbsr gaddr
        stu PBL
        lda GDX+1
        anda #7
        sta PBS                 ; a line's first dot in its byte
        lda GX2+1
        anda #7
        sta PBE                 ;   and its last
        eora #7
        ora PBS
        sta PBALN
        ldd GX2
        subd GDX
        addb PBS
        adca #0
        lbsr lsrd3
        incb
        stb PBNB0               ; bytes a line
        ldb GY2+1
        subb GDY+1
        incb
        stb PBNL                ; lines
        clr PBD
; a line from its first byte
pbln:   ldd PBL
        std PBA
        lda PBNB0
        sta PBNB
; a byte: PBK dots in it, PBCV the ones the box covers, PBSH the bits past
; the last one
pbbyte: ldx #lmasks
        clra
        ldb PBNB
        cmpb PBNB0
        bne .m
        lda PBS                 ; the line's first byte
.m:     ldb a,x
        stb PBCV
        nega
        adda #8
        clr PBSH
        ldb PBNB
        decb
        bne .k
        ldb PBE                 ; the line's last byte
        ldx #rmasks
        ldb b,x
        andb PBCV
        stb PBCV
        ldb #7
        subb PBE
        stb PBSH
        pshs b
        suba ,s+
.k:     sta PBK
        rts
; The byte's dots (PBD, in the low bits) to VRAM through PBFL, then the next
; byte, or the next line; GERR set past the box's end
pbput:  ldb PBD
        lda PBSH
        beq .p
.s:     lslb
        deca
        bne .s
.p:     tfr b,a
        ldb PBCV
        ldx PBA
        jsr [PBFL]              ; A the dots set, B the dots covered, X the byte
        clr PBD
        ldx PBA
        leax 1,x
        stx PBA
        dec PBNB
        bne pbbyte
        ldd PBL
        addd #80
        std PBL
        dec PBNL
        bne pbln
        inc GERR
        rts

        org auto
; PGBLK1 1C: +1 S', +3 box, +B CL, +C F, +D B, +E the dots (1: drawn)
pgblk1: lda SH_DAT+8
        anda #7
        sta GCOL
        lda SH_DAT+9
        cmpa #5
        lbhi errfn
        sta GFN
        lbsr setop
        ldx #SH_DAT
        lbsr gbox
        lda #2                  ; one pass (as the last plane of PGBLK2)
        sta XST
        ldx #pbf1
pggo:   stx PBFL
        lbsr pbinit
        ldu #pgb
        ldx #SH_DAT+11
        ldb SH_DAT+10
        lbra eachgo
; the dots set drawn as PLOP says
        org auto
pbf1:   tsta
        lbne hbyte
        rts

; PGBLK2 1E: +1 S', +3 box, +C F (0, 2-5), +D B, +E the blue dots, red, green
        org auto
pgblk2: lda SH_DAT+9
        cmpa #5
        lbhi errfn
        cmpa #1
        lbeq errfn
        sta GFN
        ldx #SH_DAT
        lbsr gbox
        ldx #pbf2
        lbra pggo
; A byte of PUT BLOCK's dots
        org auto
pgb:    tst GERR
        bne .x                  ; all the planes done
        tst PBALN
        beq .al
        ldb #8
        stb PBJ
        ldb PBD
.b:     lsla
        rolb
        dec PBK
        beq .e
.n:     dec PBJ
        bne .b
        stb PBD
.x:     rts
.e:     stb PBD
        pshs a
        lbsr pbput
        puls a
        clrb
        tst GERR
        beq .n
.pd:    lda XST                 ; the plane is done: the rest of the byte is padding
        cmpa #2
        bhs .x
        inc XST
        lbra restart
.al:    sta PBD                 ; whole bytes: the data byte as it is
        lbsr pbput
        tst GERR
        beq .x
        bra .pd
; the dots covered put in plane XST's byte as GFN says (0 PSET, 2 OR, 3 AND,
; 4 XOR, 5 NOT: the pattern inverted, as PSET)
        org auto
pbf2:   tstb
        beq .r
        pshs d
        lbsr plane
        ldu #pb2op
        ldb GFN
        lslb
        leau b,u
        lda ,s                  ; the 1s
        ldb ,u
        lbsr apply
        lda ,s                  ; the 0s
        coma
        anda 1,s
        ldb 1,u
        lbsr apply
        puls d
.r:     rts
; for each function: what a 1, a 0 does (apply)
        org auto
pb2op:  fcb 1,0, 3,3, 1,3, 3,0, 2,3, 0,1

        org auto
; ---------------------------------------------------------------- CCOLOR
; CCOLOR 1A: +3 X1, +5 Y1, +7 X2, +9 Y2, +B N (1-8), +C N x (old colour, new colour)
ccolor: lda SH_DAT+8
        lbeq err43
        cmpa #8
        lbhi err43
        ldx #SH_DAT
        lbsr corners
        lbsr norm
        ldd GY1                 ; the lines on the screen (HLINE clips the dots)
        bpl .c1
        clra
        clrb
        std GY1
.c1:    ldd GY2
        cmpd #199
        ble .l
        ldd #199
        std GY2
.l:     ldd GY2
        cmpd GY1
        blt .r
        ldu #ccbyte
        lbsr hlinev
        ldd GY1
        addd #1
        std GY1
        bra .l
.r:     rts

        org auto
; recolour dots A of byte X (for HLINE: TMP is its; XST+4 the dots, XST+5 a count,
; GCOL the dots to change, GDX the pairs left)
ccbyte: sta XST+4
        lda ,x
        sta XST
        lda 4000h,x
        sta XST+1
        lda -8000h,x
        sta XST+2
        clr XST+3               ; dots done
        ldu #SH_DAT+9
        lda SH_DAT+8
        sta GDX
.pair:  lda XST+3               ; the dots still of the old colour
        coma
        anda XST+4
        sta GCOL
        ldb ,u
        ldy #XST
        lda #3
        sta XST+5
.po:    lda ,y+                 ; each plane: its dots as the old colour's bit
        lsrb
        bcs .o
        coma
.o:     anda GCOL
        sta GCOL
        dec XST+5
        bne .po
        tsta
        beq .next
        ora XST+3               ; they get the new colour
        sta XST+3
        ldb 1,u
        ldy #XST
        lda #3
        sta XST+5
.pl:    lda ,y
        lsrb
        bcc .z
        ora GCOL
        bra .w
.z:     coma
        ora GCOL
        coma
.w:     sta ,y+
        dec XST+5
        bne .pl
.next:  leau 2,u
        dec GDX
        bne .pair
        lda XST
        sta ,x
        lda XST+1
        sta 4000h,x
        lda XST+2
        sta -8000h,x
        rts

        org auto
; ---------------------------------------------------------------- GRAPHIC CURSOR
; GCURS 1F: +3 cursor colour, +4 N (1-10), +5 X, +7 Y; the operator moves a + with
; the cursor keys (SHIFT: 20 dots; 1-9, 0: the step) and takes a point with
; RETURN. Returns +3 N x (X, Y).
gcurs:  lda SH_DAT+1
        lbeq err41
        cmpa #10
        lbhi err41
        sta TMP+6
        lda SH_DAT
        anda #7
        bne .c
        lda #7
.c:     sta GCOL
        lda #4                  ; XOR
        sta GFN
        lbsr setop
        ldd SH_DAT+2
        std GSX
        ldd SH_DAT+4
        std GSY
        lda #1
        sta EDMOD
        ldx #SH_DAT
        stx PLOTV               ; where the points go
.loop:  lbsr gcdraw
.wk:    tst ABORT
        bne .end
        lbsr keyget
        bcs .wk
        lbsr gcdraw
        cmpb #0Dh
        bne .k1
        ldx PLOTV
        ldd GSX
        std ,x++
        ldd GSY
        std ,x++
        stx PLOTV
        dec TMP+6
        bne .loop
.end:   rts
.k1:    cmpb #'0'
        blo .k2
        cmpb #'9'
        bhi .k2
        subb #'0'
        bne .st
        ldb #10
.st:    stb EDMOD
        bra .loop
.k2:    ldx #gckeys
.kf:    lda ,x
        beq .loop
        pshs b
        cmpa ,s+
        beq .hit
        leax 3,x
        bra .kf
.hit:   ldb 2,x                 ; the step (0: the one set)
        bne .h1
        ldb EDMOD
.h1:    clr TMP+4
        stb TMP+5
        lda 1,x                 ; the direction
        beq .up
        deca
        beq .dn
        deca
        beq .lt
        ldd GSX                 ; right
        addd TMP+4
        cmpd #639
        ble .sx
        ldd #639
.sx:    std GSX
        bra .loop
.lt:    ldd GSX
        subd TMP+4
        bpl .sx
        clra
        clrb
        bra .sx
.up:    ldd GSY
        subd TMP+4
        bpl .sy
        clra
        clrb
.sy:    std GSY
        lbra .loop
.dn:    ldd GSY
        addd TMP+4
        cmpd #199
        ble .sy
        ldd #199
        bra .sy

; key, direction (0 up 1 down 2 left 3 right), step (0: the set one)
        org auto
gckeys: fcb 1Eh,0,0, 1Fh,1,0, 1Dh,2,0, 1Ch,3,0
        fcb 19h,0,20, 1Ah,1,20, 02h,2,20, 06h,3,20
        fcb 0

; the + at GSX, GSY (XOR)
        org auto
gcdraw: pshs b
        ldd GSY
        std GY1
        ldd GSX
        subd #3
        std GX1
        lda #7
.h:     pshs a
        lbsr plot
        ldd GX1
        addd #1
        std GX1
        puls a
        deca
        bne .h
        ldd GSX
        std GX1
        ldd GSY
        subd #3
        std GY1
        lda #7
.v:     pshs a
        ldd GY1
        cmpd GSY
        beq .skip
        lbsr plot
.skip:  ldd GY1
        addd #1
        std GY1
        puls a
        deca
        bne .v
        puls b,pc
