; F-BASIC: arithmetic (included by fbasic30.asm).
;
; FAC1 (74h) and FAC2 (82h): exponent (value = 0.1mmm.. (binary) x 2^(e-80h), e = 0:
; zero), mantissa bytes 1-7 (most significant first, top bit always 1), sign (00h /
; FFh), and a guard byte at +9 for rounding. An integer is at +2, +3. In memory a
; single is 4 bytes and a double 8: the exponent, then the mantissa with the sign
; in the top bit (where the FAC's is always 1). Zero is all zero bytes.
;
; Binary operations work on FAC2 (left) and FAC1 (right) of the same type, FAC1T,
; and leave the result in FAC1. Reals are worked out to 64 bits and rounded to the
; type: 24 bits for single, 56 for double.

; ---------------------------------------------------------------- moves
        org auto
; X -> FAC1, as type FAC1T (2, 4 or 8)
movfm:  lda <FAC1T
        cmpa #2
        bne .r
        ldd ,x
        std <FAC1+2
        rts
.r:     clr <FAC1G
        clr <FAC1+8
        ldd ,x
        sta <FAC1
        bne .nz
        lbra fzero
.nz:    tstb
        bpl .p
        com <FAC1+8
.p:     orb #80h
        stb <FAC1+1
        ldd 2,x
        std <FAC1+2
        lda <FAC1T
        cmpa #8
        beq .d
        clra
        clrb
        std <FAC1+4
        std <FAC1+6
        rts
.d:     ldd 4,x
        std <FAC1+4
        ldd 6,x
        std <FAC1+6
        rts

; X -> FAC2, as type FAC2T
movf2:  lda <FAC2T
        cmpa #2
        bne .r
        ldd ,x
        std <FAC2+2
        rts
.r:     clr <FAC2G
        clr <FAC2+8
        ldd ,x
        sta <FAC2
        bne .nz
        clr <FAC2
        rts
.nz:    tstb
        bpl .p
        com <FAC2+8
.p:     orb #80h
        stb <FAC2+1
        ldd 2,x
        std <FAC2+2
        lda <FAC2T
        cmpa #8
        beq .d
        clra
        clrb
        std <FAC2+4
        std <FAC2+6
        rts
.d:     ldd 4,x
        std <FAC2+4
        ldd 6,x
        std <FAC2+6
        rts

; FAC1 -> X, as type FAC1T
movmf:  lda <FAC1T
        cmpa #2
        bne .r
        ldd <FAC1+2
        std ,x
        rts
.r:     lda <FAC1
        bne .nz
        clrb
        std ,x
        std 2,x
        lda <FAC1T
        cmpa #8
        bne .e
        std 4,x
        std 6,x
.e:     rts
.nz:    ldb <FAC1+1
        andb #7Fh
        tst <FAC1+8
        bpl .p
        orb #80h
.p:     std ,x
        ldd <FAC1+2
        std 2,x
        lda <FAC1T
        cmpa #8
        bne .e
        ldd <FAC1+4
        std 4,x
        ldd <FAC1+6
        std 6,x
        rts

        org auto
; FAC1 -> FAC2 with the type
f1to2:  ldd <FAC1
        std <FAC2
        ldd <FAC1+2
        std <FAC2+2
        ldd <FAC1+4
        std <FAC2+4
        ldd <FAC1+6
        std <FAC2+6
        ldd <FAC1+8
        std <FAC2+8
        lda <FAC1T
        sta <FAC2T
        rts

; FAC2 -> FAC1 with the type
f2to1:  ldd <FAC2
        std <FAC1
        ldd <FAC2+2
        std <FAC1+2
        ldd <FAC2+4
        std <FAC1+4
        ldd <FAC2+6
        std <FAC1+6
        ldd <FAC2+8
        std <FAC1+8
        lda <FAC2T
        sta <FAC1T
        rts

        org auto
; FAC1 <-> FAC2 with the types
fswap:  ldx #FAC1
        ldb #10
.l:     lda ,x
        pshs a
        lda FAC2-FAC1,x
        sta ,x+
        puls a
        sta FAC2-FAC1-1,x
        decb
        bne .l
        lda <FAC1T
        ldb <FAC2T
        sta <FAC2T
        stb <FAC1T
        rts

; FAC1 = 0 (the type stays)
fzero:  clra
        clrb
        std <FAC1
        std <FAC1+2
        std <FAC1+4
        std <FAC1+6
        std <FAC1+8
        rts

; ---------------------------------------------------------------- normalizing and rounding
        org auto
; Shift FAC1's mantissa and guard left until the top bit is 1; zero if it is all 0.
fnorm:  ldb #8
.byte:  lda <FAC1+1
        bne .bits
        lda <FAC1
        suba #8
        bls .zero
        sta <FAC1
        ldx #FAC1
        lda 2,x
        sta 1,x
        lda 3,x
        sta 2,x
        lda 4,x
        sta 3,x
        lda 5,x
        sta 4,x
        lda 6,x
        sta 5,x
        lda 7,x
        sta 6,x
        lda 9,x
        sta 7,x
        clr 9,x
        decb
        bne .byte
.zero:  lbra fzero
.bits:  bmi .r
.bl:    lsl <FAC1G
        rol <FAC1+7
        rol <FAC1+6
        rol <FAC1+5
        rol <FAC1+4
        rol <FAC1+3
        rol <FAC1+2
        rol <FAC1+1
        dec <FAC1
        beq .zero
        tst <FAC1+1
        bpl .bl
.r:     rts

; Round FAC1 to its type (single: 24 bits, double: 56) and clear the bits after.
fround: lda <FAC1T
        cmpa #4
        beq .s
        tst <FAC1G
        bpl .done
        ldx #FAC1+7
        bsr incm
        bra .done
.s:     tst <FAC1+4
        bpl .sc
        ldx #FAC1+3
        bsr incm
.sc:    clra
        clrb
        std <FAC1+4
        std <FAC1+6
.done:  clr <FAC1G
        rts

; Add 1 to FAC1's mantissa at X and the bytes before it; a carry out of the top
; makes it 1.0 (80h, exponent + 1).
incm:   inc ,x
        bne .r
        leax -1,x
        cmpx #FAC1
        bne incm
        lda #80h
        sta <FAC1+1
        inc <FAC1
        lbeq overfl
.r:     rts

; ---------------------------------------------------------------- add, subtract
        org auto
; FAC1 = FAC2 - FAC1
fsub:   com <FAC1+8
; FAC1 = FAC2 + FAC1
fadd:   clr <FAC1G
        clr <FAC2G
        tst <FAC2
        lbeq .done
        lda <FAC1
        bne .go
        ldd <FAC2
        std <FAC1
        ldd <FAC2+2
        std <FAC1+2
        ldd <FAC2+4
        std <FAC1+4
        ldd <FAC2+6
        std <FAC1+6
        lda <FAC2+8
        sta <FAC1+8
        lbra .done
.go:    cmpa <FAC2
        bhs .ok
        lda <FAC1T              ; FAC1 the bigger one
        pshs a
        lda <FAC2T
        pshs a
        lbsr fswap
        puls a
        sta <FAC2T
        puls a
        sta <FAC1T
        lda <FAC1
.ok:    suba <FAC2
        cmpa #65
        lbhs .round              ; FAC2 too small to count
        ldx #FAC2
.bs:    cmpa #8
        blo .bits
        pshs a
        lda 7,x
        sta 9,x
        lda 6,x
        sta 7,x
        lda 5,x
        sta 6,x
        lda 4,x
        sta 5,x
        lda 3,x
        sta 4,x
        lda 2,x
        sta 3,x
        lda 1,x
        sta 2,x
        clr 1,x
        puls a
        suba #8
        bra .bs
.bits:  tsta
        beq .al
.bl:    lsr 1,x
        ror 2,x
        ror 3,x
        ror 4,x
        ror 5,x
        ror 6,x
        ror 7,x
        ror 9,x
        deca
        bne .bl
.al:    lda <FAC1+8
        eora <FAC2+8
        bmi .sub
        lda <FAC1G
        adda <FAC2G
        sta <FAC1G
        ldx #FAC1+7
        ldu #FAC2+7
        ldb #7
.a:     lda ,x
        adca ,u
        sta ,x
        leax -1,x
        leau -1,u
        decb
        bne .a
        bcc .round
        ror <FAC1+1
        ror <FAC1+2
        ror <FAC1+3
        ror <FAC1+4
        ror <FAC1+5
        ror <FAC1+6
        ror <FAC1+7
        ror <FAC1G
        inc <FAC1
        lbeq overfl
        bra .round
.sub:   lda <FAC1G
        suba <FAC2G
        sta <FAC1G
        ldx #FAC1+7
        ldu #FAC2+7
        ldb #7
.s:     lda ,x
        sbca ,u
        sta ,x
        leax -1,x
        leau -1,u
        decb
        bne .s
        bcc .norm
        com <FAC1+8             ; FAC2 was bigger: negate the mantissa
        ldx #FAC1
        com 9,x
        com 7,x
        com 6,x
        com 5,x
        com 4,x
        com 3,x
        com 2,x
        com 1,x
        inc 9,x
        bne .norm
        ldx #FAC1+7
.n:     inc ,x
        bne .norm
        leax -1,x
        cmpx #FAC1
        bne .n
.norm:  lbsr fnorm
        tst <FAC1
        beq .done
.round: lbra fround
.done:  rts

        org auto
; FAC1 = -FAC1 (any number type)
fneg:   lda <FAC1T
        cmpa #2
        beq .i
        tst <FAC1
        beq .r
        com <FAC1+8
.r:     rts
.i:     ldd <FAC1+2
        cmpd #8000h
        beq .ovf
        coma
        comb
        addd #1
        std <FAC1+2
        rts
.ovf:   lda #4                  ; -(-32768) is 32768: single
        lbsr fcvt
        com <FAC1+8
        rts

; ---------------------------------------------------------------- multiply
        org auto
; FAC1 = FAC2 * FAC1
fmul:   lda <FAC1
        lbeq fzero
        lda <FAC2
        lbeq fzero
        lda <FAC1+8
        eora <FAC2+8
        sta <SGNTMP
        clra
        ldb <FAC1
        addb <FAC2
        adca #0
        subd #80h
        std <EXPT
        ldx #ACC
        ldb #14
.c:     clr ,x+
        decb
        bne .c
        ldb #7
        lda <FAC1T
        cmpa #4
        bne .n
        ldb #3
.n:     stb <MN
        stb <MI
.li:    ldb <MN
        stb <MJ
        ldx #FAC1
        lda <MI
        lda a,x
        beq .ni
.lj:    ldx #FAC1
        lda <MI
        lda a,x
        ldx #FAC2
        ldb <MJ
        ldb b,x
        beq .nj
        mul
        std <TMP1
        lda <MI
        adda <MJ
        ldx #ACC-1
        leax a,x
        ldd <TMP1
        addb ,x
        stb ,x
        adca -1,x
        sta -1,x
        bcc .nj
        leax -2,x
.cp:    inc ,x
        bne .nj
        leax -1,x
        bra .cp
.nj:    dec <MJ
        bne .lj
.ni:    dec <MI
        bne .li
        lda <ACC
        bmi .nrm
        ldx #ACC
        lsl 8,x
        rol 7,x
        rol 6,x
        rol 5,x
        rol 4,x
        rol 3,x
        rol 2,x
        rol 1,x
        rol ,x
        ldd <EXPT
        subd #1
        std <EXPT
.nrm:   ldd <ACC
        std <FAC1+1
        ldd <ACC+2
        std <FAC1+3
        ldd <ACC+4
        std <FAC1+5
        lda <ACC+6
        sta <FAC1+7
        lda <ACC+7
        sta <FAC1G
        lda <SGNTMP
        sta <FAC1+8
; Set FAC1's exponent from EXPT (zero if too small, Overflow if too big), round.
setexp: ldd <EXPT
        ble .z
        tsta
        lbne overfl
        stb <FAC1
        lbra fround
.z:     lbra fzero

; ---------------------------------------------------------------- divide
        org auto
; FAC1 = FAC2 / FAC1
fdiv:   lda <FAC1
        bne .nz
        ldb #11                 ; Division By Zero
        lbra error
.nz:    lda <FAC2
        lbeq fzero
        lda <FAC1+8
        eora <FAC2+8
        sta <SGNTMP
        clra
        ldb <FAC2
        subb <FAC1
        sbca #0
        addd #80h
        std <EXPT
        clr <R
        ldd <FAC2+1
        std <R+1
        ldd <FAC2+3
        std <R+3
        ldd <FAC2+5
        std <R+5
        lda <FAC2+7
        sta <R+7
        clr <R+8
        ldx #R+1                ; R >= the divisor: R / 2 first
        ldu #FAC1+1
        ldb #7
.cmp:   lda ,x+
        cmpa ,u+
        bne .ne
        decb
        bne .cmp
.ne:    blo .lt
        ldx #R
        lsr 1,x
        ror 2,x
        ror 3,x
        ror 4,x
        ror 5,x
        ror 6,x
        ror 7,x
        ror 8,x
        ldd <EXPT
        addd #1
        std <EXPT
.lt:    clra
        clrb
        std <Q
        std <Q+2
        std <Q+4
        std <Q+6
        ldb #64
        lda <FAC1T
        cmpa #4
        bne .n
        ldb #32
.n:     stb <MN
.loop:  ldx #R
        lsl 8,x
        rol 7,x
        rol 6,x
        rol 5,x
        rol 4,x
        rol 3,x
        rol 2,x
        rol 1,x
        rol ,x
        ldx #R+7
        ldu #FAC1+7
        ldb #7
        andcc #0FEh
.s:     lda ,x
        sbca ,u
        sta ,x
        leax -1,x
        leau -1,u
        decb
        bne .s
        lda ,x
        sbca #0
        sta ,x
        bcc .one
        ldx #R+7                ; it did not go: add back
        ldu #FAC1+7
        ldb #7
        andcc #0FEh
.a:     lda ,x
        adca ,u
        sta ,x
        leax -1,x
        leau -1,u
        decb
        bne .a
        lda ,x
        adca #0
        sta ,x
        andcc #0FEh
        bra .q
.one:   orcc #1
.q:     ldx #Q
        rol 7,x
        rol 6,x
        rol 5,x
        rol 4,x
        rol 3,x
        rol 2,x
        rol 1,x
        rol ,x
        dec <MN
        bne .loop
        lda <FAC1T
        cmpa #4
        beq .sg
        ldd <Q
        std <FAC1+1
        ldd <Q+2
        std <FAC1+3
        ldd <Q+4
        std <FAC1+5
        lda <Q+6
        sta <FAC1+7
        lda <Q+7
        sta <FAC1G
        bra .e
.sg:    ldd <Q+4
        std <FAC1+1
        ldd <Q+6
        std <FAC1+3
        clr <FAC1+5
        clr <FAC1G
.e:     lda <SGNTMP
        sta <FAC1+8
        lbra setexp

; ---------------------------------------------------------------- compare
        org auto
; B = the sign of FAC1 - FAC2 (FFh, 0, 1), reals of the same type
fcmp:   lda <FAC1
        bne .a
        clr <FAC1+8
.a:     lda <FAC2
        bne .b
        clr <FAC2+8
.b:     lda <FAC1+8
        cmpa <FAC2+8
        beq .same
        ldb #1                  ; signs differ: FAC1 positive -> 1
        tsta
        beq .r
        negb
.r:     rts
.same:  ldx #FAC1
        ldu #FAC2
        lda ,x+
        cmpa ,u+
        bne .ne
        tsta                    ; both 0, whatever the mantissas hold
        beq .eq
        ldb #7
        lda <FAC1T              ; a single has 3 bytes of mantissa
        cmpa #4
        bne .l
        ldb #3
.l:     lda ,x+
        cmpa ,u+
        bne .ne
        decb
        bne .l
.eq:    clrb
        rts
.ne:    ldb #1                  ; |FAC1| > |FAC2|: 1
        bhi .s
        negb
.s:     tst <FAC1+8
        bpl .r
        negb
        rts

; B = the sign of FAC1 (FFh, 0, 1), any number type
fsign:  lda <FAC1T
        cmpa #2
        bne .r
        ldd <FAC1+2
        beq .z
        ldb #1
        tsta
        bpl .x
        negb
.x:     rts
.z:     clrb
        rts
.r:     clrb
        tst <FAC1
        beq .x
        incb
        tst <FAC1+8
        bpl .x
        negb
        rts

; ---------------------------------------------------------------- type conversion
        org auto
; FAC1 to type A (2, 4 or 8). Integer from real rounds (CINT); Overflow outside
; -32768..32767. Strings: Type Mismatch.
fcvt:   ldb <FAC1T
        cmpb #3
        beq .tm
        cmpa #3
        beq .tm
        cmpa <FAC1T
        beq .r
        cmpb #2
        beq itof
        cmpa #2
        beq .toi
        sta <FAC1T              ; single <-> double
        cmpa #8
        beq .r
        clr <FAC1G              ; to single: round
        lbra fround
.r:     rts
.tm:    lbra tmerr
.toi:   lbsr fcint
        lda #2
        sta <FAC1T
        rts

; FAC1 integer -> real of type A
itof:   pshs a
        ldd <FAC1+2
        clr <FAC1+8
        tsta
        bpl .p
        com <FAC1+8
        coma
        comb
        addd #1
.p:     std <FAC1+1
        clra
        clrb
        std <FAC1+3
        std <FAC1+5
        sta <FAC1+7
        sta <FAC1G
        lda #90h
        sta <FAC1
        puls a
        sta <FAC1T
        lbra fnorm

toint:  lda #2
        bra fcvt
tosng:  lda #4
        bra fcvt
todbl:  lda #8
        bra fcvt

; D -> FAC1 as an integer
givd:   std <FAC1+2
        lda #2
        sta <FAC1T
        rts

        org auto
; Real FAC1 -> integer at FAC1+2 and D, rounded half away from 0 (CINT); Overflow
; outside -32768..32767. FAC1T is left alone.
fcint:  lda <FAC1
        cmpa #80h
        bhi .big
        blo .z                  ; below 0.5
        ldd #1                  ; 0.5 .. 1: 1
        bra .sg
.z:     clra
        clrb
        bra .st
.big:   cmpa #90h
        bhi .ovf
        ldd <FAC1+1
        std <TMP1
        ldb <FAC1+3             ; the bits after the integer part
        stb <TMP2
        ldb #90h
        subb <FAC1
        beq .rnd
.sh:    lsr <TMP1
        ror <TMP1+1
        ror <TMP2
        decb
        bne .sh
.rnd:   ldd <TMP1
        tst <TMP2
        bpl .sg
        addd #1
        bcs .ovf
.sg:    tst <FAC1+8
        bpl .pos
        cmpd #8000h
        bhi .ovf
        coma
        comb
        addd #1
        bra .st
.pos:   cmpd #7FFFh
        bhi .ovf
.st:    std <FAC1+2
        rts
.ovf:   lbra overfl

; FAC1 (any number) -> D, rounding, -32768..32767 (Overflow outside). FAC1 is lost.
frcint: lda <FAC1T
        cmpa #2
        beq .i
        cmpa #3
        lbeq tmerr
        bsr fcint
.i:     ldd <FAC1+2
        rts

; Drop FAC1's fraction (toward zero): FIX
ffix:   lda <FAC1T
        cmpa #2
        beq .r
        lda <FAC1
        cmpa #80h
        lbls fzero
        suba #80h               ; integer bits
        cmpa #56
        bhs .r
        ldx #FAC1+1             ; whole bytes kept
.b:     cmpa #8
        blo .bits
        leax 1,x
        suba #8
        bra .b
.bits:  ldb #0FFh               ; mask of the bits kept in this byte
        tsta
        beq .m
.ml:    lsrb
        deca
        bne .ml
.m:     comb
        stb <TMP1
        lda ,x
        anda <TMP1
        sta ,x+
.cl:    cmpx #FAC1+8
        bhs .r
        clr ,x+
        bra .cl
.r:     clr <FAC1G
        rts

; INT: the greatest integer not above FAC1
fint:   lda <FAC1T
        cmpa #2
        beq .r
        tst <FAC1+8
        bpl ffix
        lbsr f1to2              ; negative: FIX, then - 1 if anything went
        bsr ffix
        lbsr fcmp
        tstb
        beq .r
        lbsr f1to2
        ldx #CONE
        lbsr movfm
        com <FAC1+8             ; FAC1 = FAC2 + (-1)
        lbra fadd
.r:     rts

; ---------------------------------------------------------------- with constants
        org auto
; FAC1 = the double constant at X (FAC1T = 8)
movf1d: lda #8
        sta <FAC1T
        lbra movfm

; FAC1 = the constant at X as the functions' type (NUMTYP)
movfc:  lda <NUMTYP
        sta <FAC1T
        lbra movfm

        org auto
; FAC2 = the constant / temporary at X, as FAC1's type
movf2c: lda <FAC1T
        sta <FAC2T
        lbra movf2

; FAC1 = FAC1 op [X] (a constant or temporary, read as FAC1's type)
faddx:  bsr movf2c
        lbra fadd
fmulx:  bsr movf2c
        lbra fmul
fsubx:  bsr movf2c              ; FAC1 - [X] = -([X] - FAC1)
        lbsr fsub
        lbra fneg
frsubx: bsr movf2c              ; [X] - FAC1
        lbra fsub
fdivx:  pshs x                  ; FAC1 / [X]
        lbsr f1to2
        puls x
        lbsr movfm
        lbra fdiv
frdivx: bsr movf2c              ; [X] / FAC1
        lbra fdiv

; ---------------------------------------------------------------- powers of ten
        org auto
; FAC1 (double) = FAC1 * 10^D (D signed)
fscale: std <DECEXP
        beq .r
        ldx #FT5                ; the value
        lbsr movmf
        ldd <DECEXP
        bpl .pos
        coma
        comb
        addd #1
.pos:   cmpd #32
        bls .one
        subd #32                ; more than 32: 10^32 first
        pshs d
        ldx #FT5
        lbsr movf1d
        ldx #CE32
        tst <DECEXP
        bmi .d32
        lbsr fmulx
        puls d
        bra fscale
.d32:   lbsr fdivx
        puls d
        coma
        comb
        addd #1
        bra fscale
.one:   stb <TMP6               ; the power 10^n in FAC1
        ldx #CONE
        lbsr movf1d
        ldx #CE32
        ldb #32
.bit:   pshs b,x
        bitb <TMP6
        beq .nx
        lbsr fmulx
.nx:    puls b,x
        leax -8,x
        lsrb
        bne .bit
        ldx #FT5                ; value * or / the power
        tst <DECEXP
        bmi .div
        lbra fmulx
.div:   lbra frdivx
.r:     rts

; FAC1 = 10^B (double)
p10b:   pshs b
        ldx #CONE
        lbsr movf1d
        puls b
        clra
        bra fscale

; X = the 7-byte integer 10^B (D kept)
p10i:   pshs d
        lda #7
        mul
        ldx #P10TAB
        leax d,x
        puls d,pc

; ---------------------------------------------------------------- number input
        org auto
; The number at [TP] -> FAC1, TP after it. fin8: as double.
fin8:   lda #8
        bra fin0
fin:    clra
fin0:   sta <NUMTYP
        ldx #ACC                ; M: 8-byte integer
        ldb #8
.c:     clr ,x+
        decb
        bne .c
        clra
        clrb
        std <DECEXP
        sta <DIGCNT
        sta <DOTSEEN
        sta <EXPVAL
        sta <EXPSGN
        sta <FLAG1              ; 1: E, 2: D
        ldx <TP
        lda ,x
        cmpa #'&'
        lbeq .amp
.dig:   lda ,x
        cmpa #'.'
        bne .nd
        tst <DOTSEEN
        lbne .end
        inc <DOTSEEN
        leax 1,x
        bra .dig
.nd:    cmpa #'0'
        blo .ex
        cmpa #'9'
        bhi .ex
        leax 1,x
        suba #'0'
        tst <DIGCNT
        bne .sig
        tsta
        bne .sig
        tst <DOTSEEN            ; a leading zero
        beq .dig
        ldd <DECEXP
        subd #1
        std <DECEXP
        bra .dig
.sig:   ldb <DIGCNT
        cmpb #19
        bhs .over
        inc <DIGCNT
        pshs x
        lbsr mul10
        puls x
        tst <DOTSEEN
        beq .dig
        ldd <DECEXP
        subd #1
        std <DECEXP
        bra .dig
.over:  inc <DIGCNT             ; digits past 19 only scale
        bne .ov2
        dec <DIGCNT
.ov2:   tst <DOTSEEN
        bne .dig
        ldd <DECEXP
        addd #1
        std <DECEXP
        bra .dig
.ex:    ldb #1
        cmpa #'E'
        beq .e2
        cmpa #'e'
        beq .e2
        ldb #2
        cmpa #'D'
        beq .e2
        cmpa #'d'
        bne .sfx
.e2:    lda 1,x                 ; only with a digit or a sign after it
        cmpa #'+'
        beq .eok
        cmpa #'-'
        beq .eok
        cmpa #'0'
        blo .sfx
        cmpa #'9'
        bhi .sfx
.eok:   stb <FLAG1
        leax 1,x
        lda ,x
        cmpa #'+'
        beq .es
        cmpa #'-'
        bne .ed
        com <EXPSGN
.es:    leax 1,x
.ed:    lda ,x
        suba #'0'
        blo .sfx
        cmpa #9
        bhi .sfx
        leax 1,x
        pshs a
        lda <EXPVAL
        ldb #10
        mul
        addb ,s+
        tsta
        bne .eo
        cmpb #100
        blo .eok2
.eo:    ldb #100
.eok2:  stb <EXPVAL
        bra .ed
.sfx:   lda ,x
        ldb #2
        cmpa #'%'
        beq .force
        ldb #4
        cmpa #'!'
        beq .force
        ldb #8
        cmpa #'#'
        bne .end
.force: stb <NUMTYP
        leax 1,x
.end:   stx <TP
        lda <NUMTYP             ; the type
        bne .typ
        lda #8
        ldb <FLAG1
        bitb #2
        bne .typ
        ldb <DIGCNT
        cmpb #7
        bhi .typ
        lda #4
        ldb <FLAG1
        bne .typ
        tst <DOTSEEN
        bne .typ
        ldd <ACC                ; an integer if it fits
        bne .s
        ldd <ACC+2
        bne .s
        ldd <ACC+4
        bne .s
        ldd <ACC+6
        cmpd #7FFFh
        bhi .s
        lbra givd
.s:     lda #4
.typ:   sta <NUMTYP
        ldd <ACC                ; the value: M * 10^(DECEXP +- EXPVAL)
        std <FAC1+1
        ldd <ACC+2
        std <FAC1+3
        ldd <ACC+4
        std <FAC1+5
        lda <ACC+6
        sta <FAC1+7
        lda <ACC+7
        sta <FAC1G
        clr <FAC1+8
        lda #80h+64
        sta <FAC1
        lda #8
        sta <FAC1T
        lbsr fnorm
        tst <FAC1
        beq .conv
        lbsr fround
        clra
        ldb <EXPVAL
        tst <EXPSGN
        beq .ep
        coma
        comb
        addd #1
.ep:    addd <DECEXP
        lbsr fscale
.conv:  lda <NUMTYP
        lbra fcvt
        ; &H / &O / & numbers: unsigned 16 bits
.amp:   leax 1,x
        clra
        clrb
        std <TMP1
        lda ,x
        anda #0DFh
        cmpa #'H'
        beq .hex
        cmpa #'O'
        bne .oct
        leax 1,x
.oct:   lda ,x
        suba #'0'
        blo .ae
        cmpa #7
        bhi .ae
        leax 1,x
        ldb #3
.o3:    lsl <TMP1+1
        rol <TMP1
        lbcs overfl
        decb
        bne .o3
        ora <TMP1+1
        sta <TMP1+1
        bra .oct
.hex:   leax 1,x
.hx:    lda ,x
        suba #'0'
        blo .ae
        cmpa #9
        bls .hd
        anda #0DFh              ; a-f too
        suba #7
        cmpa #10
        blo .ae
        cmpa #15
        bhi .ae
.hd:    leax 1,x
        ldb #4
.h4:    lsl <TMP1+1
        rol <TMP1
        lbcs overfl
        decb
        bne .h4
        ora <TMP1+1
        sta <TMP1+1
        bra .hx
.ae:    stx <TP
        ldd <TMP1
        lbsr givd
        tst <TMP1
        bpl .r
        lda #4                  ; 32768-65535: single, unsigned
        lbsr itof
        ldx #C65536
        lbsr faddx
.r:     rts

        org auto
; M (ACC, 8 bytes) = M * 10 + A
mul10:  pshs a
        ldx #ACC
        ldd 6,x                 ; T = M (ACC+8..ACC+15)
        std 14,x
        ldd 4,x
        std 12,x
        ldd 2,x
        std 10,x
        ldd ,x
        std 8,x
        bsr .sl                 ; M * 4
        bsr .sl
        ldd 6,x                 ; + T
        addd 14,x
        std 6,x
        ldd 4,x
        adcb 13,x
        adca 12,x
        std 4,x
        ldd 2,x
        adcb 11,x
        adca 10,x
        std 2,x
        ldd ,x
        adcb 9,x
        adca 8,x
        std ,x
        bsr .sl                 ; * 2
        puls b                  ; + the digit
        clra
        addd 6,x
        std 6,x
        bcc .r
        ldd 4,x
        addd #1
        std 4,x
        bcc .r
        ldd 2,x
        addd #1
        std 2,x
        bcc .r
        ldd ,x
        addd #1
        std ,x
.r:     rts
.sl:    lsl 7,x
        rol 6,x
        rol 5,x
        rol 4,x
        rol 3,x
        rol 2,x
        rol 1,x
        rol ,x
        rts

; ---------------------------------------------------------------- number output
        org auto
; FAC1 -> its text at FBUF (a space or "-" first, 0 at the end); X = FBUF.
; Single: 6 digits, double: 16; plain if it fits (.01 up), else d.dddddE+xx.
fout:   ldu #FBUF
        lda <FAC1T
        cmpa #2
        bne .real
        ldd <FAC1+2
        lbra iout
.real:  lda #' '
        tst <FAC1
        beq .sg
        tst <FAC1+8
        bpl .sg
        lda #'-'
.sg:    sta ,u+
        stu <STRP
        clr <FAC1+8
        tst <FAC1
        bne .nz
        ldd #3000h              ; "0"
        std ,u
        ldx #FBUF
        rts
.nz:    lda <FAC1T
        sta <NUMTYP
        ldb #6
        cmpa #8
        bne .n6
        ldb #16
.n6:    stb <NDIG
        bsr fdigs
        lbra fmtdig

; FAC1 (not 0, its sign cleared) -> NDIG (1-16) digits at DIGBUF, rounded: the
; value is 0.d1d2... x 10^XEXP
fdigs:  lda #8
        sta <FAC1T
        ldx #FT4                ; v
        lbsr movmf
        ldb <FAC1               ; X: about (e - 81h) * 0.30103 + 1
        subb #81h
        sex
        pshs d
        ldd #77
        lbsr imul16
        leas 2,s
        tfr a,b                 ; / 256 toward minus infinity
        sex
        addd #1
        std <XEXP
        lda #4
        sta <CNT1
.try:   ldx #FT4                ; w = v * 10^(digits - X)
        lbsr movf1d
        clra
        ldb <NDIG
        subd <XEXP
        lbsr fscale
        ldx #FT3
        lbsr movmf
        dec <CNT1               ; (do not go round for ever)
        beq .ok
        ldb <NDIG               ; w >= 10^digits: X + 1
        lbsr p10b
        ldx #FT3
        lbsr movf2c
        lbsr fcmp               ; 10^digits - w
        tstb
        bgt .lo
        ldd <XEXP
        addd #1
        std <XEXP
        bra .try
.lo:    ldb <NDIG               ; w < 10^(digits - 1): X - 1
        decb
        lbsr p10b
        ldx #FT3
        lbsr movf2c
        lbsr fcmp
        tstb
        ble .ok
        ldd <XEXP
        subd #1
        std <XEXP
        bra .try
.ok:    ldx #FT3                ; N = w + 0.5 as an integer (R+1..R+7)
        lbsr movf1d
        ldx #CHALF
        lbsr faddx
        lbsr fton
        ldb <NDIG               ; rounded up to 10^digits: 10^(digits - 1), X + 1
        lbsr p10i
        ldu #R+1
        ldb #7
.eq:    lda ,x+
        cmpa ,u+
        bne .dg
        decb
        bne .eq
        ldb <NDIG
        decb
        lbsr p10i
        ldu #R+1
        ldb #7
.cp:    lda ,x+
        sta ,u+
        decb
        bne .cp
        ldd <XEXP
        addd #1
        std <XEXP
.dg:    clr <DIGCNT             ; the digits: subtract powers of ten
        ldb <NDIG
.dl:    decb
        stb <MJ
        lda #'0'
        sta <MI
.sub:   ldb <MJ
        lbsr p10i
        leax 7,x
        ldu #R+8
        ldb #7
        andcc #0FEh
.sb:    lda ,-u
        sbca ,-x
        sta ,u
        decb
        bne .sb
        bcs .add
        inc <MI
        bra .sub
.add:   ldb <MJ                 ; went below: add it back
        lbsr p10i
        leax 7,x
        ldu #R+8
        ldb #7
        andcc #0FEh
.ad:    lda ,-u
        adca ,-x
        sta ,u
        decb
        bne .ad
        lda <MI
        ldx #DIGBUF
        ldb <DIGCNT
        sta b,x
        inc <DIGCNT
        ldb <MJ
        bne .dl
        rts

        org auto
; Format the digits: DIGBUF (NDIG of them), X in XEXP, after the sign at [STRP]
fmtdig: ldb <NDIG               ; K: the digits without the zeros at the end
        ldx #DIGBUF
.k:     decb
        beq .kk
        lda b,x
        cmpa #'0'
        beq .k
.kk:    incb
        stb <MI
        ldu <STRP
        ldd <XEXP
        cmpd #-1
        blt .exp
        tsta
        bmi .frac
        bne .exp
        cmpb <NDIG
        bhi .exp
        tstb
        bne .fix
.frac:  lda #'.'                ; X = 0 or -1: ".", zeros, the digits
        sta ,u+
        ldb <XEXP+1
        negb
        beq .f0
        lda #'0'
.z:     sta ,u+
        decb
        bne .z
.f0:    ldx #DIGBUF
        ldb <MI
.fd:    lda ,x+
        sta ,u+
        decb
        bne .fd
        bra .end
.fix:   stb <MJ                 ; X digits (zeros after K), "." and the rest
        ldx #DIGBUF
.fi:    lda ,x+
        dec <MI
        bpl .fo
        lda #'0'
.fo:    sta ,u+
        dec <MJ
        bne .fi
        tst <MI
        ble .end
        lda #'.'
        sta ,u+
.fr:    lda ,x+
        sta ,u+
        dec <MI
        bne .fr
        bra .end
.exp:   ldx #DIGBUF             ; d.dddE+xx
        lda ,x+
        sta ,u+
        dec <MI
        beq .ee
        lda #'.'
        sta ,u+
.er:    lda ,x+
        sta ,u+
        dec <MI
        bne .er
.ee:    lda #'E'
        ldb <NUMTYP
        cmpb #8
        bne .e1
        lda #'D'
.e1:    sta ,u+
        ldd <XEXP
        subd #1
        lda #'+'
        tstb
        bpl .e2
        lda #'-'
        negb
.e2:    sta ,u+
        lda #'0'-1
.e10:   inca
        subb #10
        bcc .e10
        addb #'0'+10
        std ,u++
.end:   clr ,u
        lda <NUMTYP
        sta <FAC1T
        ldx #FBUF
        rts

        org auto
; Integer D -> text at U (a space or "-" first, 0 after), X = FBUF
iout:   pshs d
        lda #' '
        tst ,s
        bpl .p
        lda #'-'
.p:     sta ,u+
        puls d
        tsta
        bpl .q
        coma
        comb
        addd #1
.q:     bsr udec
        clr ,u
        ldx #FBUF
        rts

; Unsigned D in decimal at U (no leading zeros), U after it
udec:   ldx #.tab
        clr <MI                 ; a digit was written
.l:     clr <MJ
.s:     subd ,x
        bcs .u
        inc <MJ
        bra .s
.u:     addd ,x++
        pshs a
        lda <MJ
        bne .w
        tst <MI
        bne .w
        cmpx #.tab+10           ; the last digit always
        bne .nw
.w:     adda #'0'
        sta ,u+
        inc <MI
.nw:    puls a
        cmpx #.tab+10
        bne .l
        rts
.tab:   fdb 10000, 1000, 100, 10, 1

; D (unsigned) in decimal to the screen
outdec: ldu #FBUF
        bsr udec
        clr ,u
        ldx #FBUF
        lbra strout0

; Positive double FAC1 (< 2^56) -> 7-byte integer at R+1 (truncated)
fton:   clra
        clrb
        std <R
        std <R+2
        std <R+4
        std <R+6
        lda <FAC1
        cmpa #80h
        bls .r
        ldd <FAC1+1
        std <R+1
        ldd <FAC1+3
        std <R+3
        ldd <FAC1+5
        std <R+5
        lda <FAC1+7
        sta <R+7
        ldb #0B8h               ; 56 - (e - 80h) bits to the right
        subb <FAC1
        bls .r
.sh:    lsr <R+1
        ror <R+2
        ror <R+3
        ror <R+4
        ror <R+5
        ror <R+6
        ror <R+7
        decb
        bne .sh
.r:     rts

; D = D * [2,s] (16 x 16, the low 16 bits)
imul16: pshs d
        lda 1,s                 ; a0 * b0
        ldb 5,s
        mul
        std <TMP4
        lda ,s                  ; a1 * b0
        ldb 5,s
        mul
        addb <TMP4
        stb <TMP4
        lda 1,s                 ; a0 * b1
        ldb 4,s
        mul
        addb <TMP4
        stb <TMP4
        ldd <TMP4
        leas 2,s
        rts

; ---------------------------------------------------------------- functions
        org auto
; The functions work in the argument's precision (single for an integer):
; NUMTYP. fnend gives the result that type.
fnbeg:  lda <FAC1T
        cmpa #3
        lbeq tmerr
        cmpa #8
        beq .d
        lda #4
.d:     sta <NUMTYP
        lbra fcvt
fnend:  lda <NUMTYP
        lbra fcvt

; FAC1 = P(FAC1) for the series at X (the count for double, the count for single,
; then the coefficients from the highest degree): Horner's rule
poly:   ldb <NUMTYP
        cmpb #8
        bne .s
        ldb ,x
        leax 2,x
        bra .go
.s:     lda ,x                  ; single: skip the highest ones
        suba 1,x
        ldb 1,x
        pshs b
        ldb #8
        mul
        leax d,x
        leax 2,x
        puls b
.go:    stb <CNT2
        pshs x
        ldx #FT1                ; x
        lbsr movmf
        ldx ,s
        lbsr movfc              ; the highest coefficient
        puls x
.l:     leax 8,x
        dec <CNT2
        beq .r
        pshs x
        ldx #FT1                ; * x
        lbsr fmulx
        ldx ,s                  ; + c
        lbsr faddx
        puls x
        bra .l
.r:     rts

; FAC1 = FAC1 * P(FAC1^2) for the series at X
polyo:  pshs x
        ldx #FT2
        lbsr movmf
        lbsr f1to2
        lbsr fmul               ; x^2
        puls x
        bsr poly
        ldx #FT2
        lbra fmulx

        org auto
; SQR
fsqr:   lbsr fnbeg
        tst <FAC1
        beq .r
        tst <FAC1+8
        lbmi fcerr
        ldx #FT3                ; a
        lbsr movmf
        lda <FAC1               ; g: the exponent halved
        suba #80h
        asra
        adda #80h
        sta <FAC1
        lda #6
        sta <CNT1
.it:    ldx #FT4                ; g = (g + a / g) / 2
        lbsr movmf
        ldx #FT3
        lbsr frdivx
        ldx #FT4
        lbsr faddx
        dec <FAC1
        dec <CNT1
        bne .it
.r:     lbra fnend

; EXP
fexp:   lbsr fnbeg
        ldx #FT3                ; x
        lbsr movmf
        ldx #CILN2              ; n = INT(x / ln 2 + 0.5)
        lbsr fmulx
        ldx #CHALF
        lbsr faddx
        lbsr fint
        lda <FAC1
        cmpa #88h
        bhi .big
        ldx #FT4
        lbsr movmf              ; n
        lbsr frcint
        std <TMP5
        ldx #FT4
        lbsr movfc
        ldx #CLN2               ; r = x - n ln 2
        lbsr fmulx
        ldx #FT3
        lbsr frsubx
        ldx #SEXP
        lbsr poly
        clra                    ; * 2^n
        ldb <FAC1
        addd <TMP5
        std <EXPT
        lbsr setexp
        lbra fnend
.big:   tst <FAC1+8
        lbpl overfl
        lbsr fzero
        lbra fnend

        org auto
; LOG
flog:   lbsr fnbeg
        tst <FAC1
        lbeq fcerr
        tst <FAC1+8
        lbmi fcerr
        ldb <FAC1               ; e
        subb #80h
        sex
        std <TMP5
        lda #80h                ; m in [0.5, 1)
        sta <FAC1
        ldx #CSQH               ; m < sqr(0.5): m * 2, e - 1
        lbsr movf2c
        lbsr fcmp
        tstb
        bpl .m
        inc <FAC1
        ldd <TMP5
        subd #1
        std <TMP5
.m:     ldx #FT3
        lbsr movmf              ; m
        ldx #CONE               ; z = (m - 1) / (m + 1)
        lbsr faddx
        ldx #FT4
        lbsr movmf
        ldx #FT3
        lbsr movfm
        ldx #CONE
        lbsr fsubx
        ldx #FT4
        lbsr fdivx
        ldx #SLOG
        lbsr polyo
        ldx #FT3
        lbsr movmf              ; ln m
        ldd <TMP5               ; + e ln 2
        lbsr givd
        lda <NUMTYP
        lbsr itof
        ldx #CLN2
        lbsr fmulx
        ldx #FT3
        lbsr faddx
        lbra fnend

        org auto
; SIN, COS, TAN
fcos:   lbsr fnbeg
        ldx #CPI2
        lbsr faddx
        bra fsin1
fsin:   lbsr fnbeg
fsin1:  bsr sinr
        lbra fnend
ftan:   lbsr fnbeg
        ldx #FT5
        lbsr movmf
        bsr sinr
        ldx #WRK                ; sin
        lbsr movmf
        ldx #FT5
        lbsr movfm
        ldx #CPI2
        lbsr faddx
        bsr sinr                ; cos
        ldx #WRK
        lbsr frdivx
        lbra fnend

; FAC1 = sin(FAC1)
sinr:   ldx #FT3                ; x - 2 pi INT(x / (2 pi) + 0.5)
        lbsr movmf
        ldx #CI2PI
        lbsr fmulx
        ldx #CHALF
        lbsr faddx
        lbsr fint
        ldx #C2PI
        lbsr fmulx
        ldx #FT3
        lbsr frsubx
        ldx #CPI2               ; above pi/2: pi - x
        lbsr movf2c
        lbsr fcmp
        tstb
        ble .lo
        ldx #CPI
        lbsr frsubx
        bra .s
.lo:    ldx #CPI2               ; below -pi/2: -pi - x
        lbsr movf2c
        com <FAC2+8
        lbsr fcmp
        tstb
        bpl .s
        ldx #CPI
        lbsr faddx
        lbsr fneg
.s:     ldx #SSIN
        lbra polyo

        org auto
; ATN
fatn:   lbsr fnbeg
        lda <FAC1+8
        pshs a
        clr <FAC1+8
        clr <ATNF               ; bit 0: 1/x, bit 1: + pi/6
        ldx #CONE               ; above 1: 1 / x
        lbsr movf2c
        lbsr fcmp
        tstb
        ble .le1
        lbsr fswap
        lbsr fdiv
        inc <ATNF
.le1:   ldx #FT3
        lbsr movmf
        ldx #CTP12              ; above tan(pi/12): (x sqr3 - 1) / (x + sqr3)
        lbsr movf2c
        lbsr fcmp
        tstb
        ble .s2
        ldx #CSQR3
        lbsr faddx
        ldx #FT4
        lbsr movmf
        ldx #FT3
        lbsr movfm
        ldx #CSQR3
        lbsr fmulx
        ldx #CONE
        lbsr fsubx
        ldx #FT4
        lbsr fdivx
        lda <ATNF
        ora #2
        sta <ATNF
.s2:    ldx #SATN
        lbsr polyo
        lda <ATNF
        bita #2
        beq .n6
        ldx #CPI6
        lbsr faddx
.n6:    lda <ATNF
        bita #1
        beq .sg
        ldx #CPI2               ; pi/2 - a
        lbsr frsubx
.sg:    puls a
        sta <FAC1+8
        tst <FAC1
        bne .r
        clr <FAC1+8
.r:     lbra fnend

; ---------------------------------------------------------------- RND
        org auto
; RND(x): x < 0 starts the sequence from x, 0 repeats the last number, > 0 (or no
; argument) the next. 0 <= RND < 1, single.
frnd:   lbsr fsign
        tstb
        lbeq .num
        bpl .next
        lda <FAC1T              ; seed from the number's bytes
        cmpa #2
        bne .r
        lda #4
        lbsr fcvt
.r:     ldd <FAC1
        eora <FAC1+3
        std RNDSEED
        ldd <FAC1+2
        std RNDSEED+2
.next:  clra                    ; seed = seed * 1664525 + 1013904223 (mod 2^32)
        clrb
        std <ACC
        std <ACC+2
        clr <MI
.li:    clr <MJ
.lj:    lda <MI
        adda <MJ
        cmpa #4
        bhs .ni
        ldb <MI                 ; seed byte of weight i
        negb
        ldx #RNDSEED+3
        lda b,x
        ldb <MJ                 ; constant byte of weight j
        negb
        ldx #.mul+3
        ldb b,x
        mul
        std <TMP1
        lda <MI
        adda <MJ
        nega
        ldx #ACC+3
        leax a,x
        ldd <TMP1
        cmpx #ACC
        beq .top
        addb ,x
        stb ,x
        adca -1,x
        sta -1,x
        bcc .nj
        leax -2,x
.cp:    cmpx #ACC-1
        beq .nj
        inc ,x
        bne .nj
        leax -1,x
        bra .cp
.top:   addb ,x
        stb ,x
.nj:    inc <MJ
        bra .lj
.ni:    inc <MI
        lda <MI
        cmpa #4
        blo .li
        ldd <ACC+2
        addd #0F35Fh
        std RNDSEED+2
        ldd <ACC
        adcb #6Eh
        adca #3Ch
        std RNDSEED
.num:   clr <FAC1+8             ; FAC1 = seed / 2^32
        ldd RNDSEED
        std <FAC1+1
        ldd RNDSEED+2
        std <FAC1+3
        clra
        clrb
        std <FAC1+5
        sta <FAC1+7
        sta <FAC1G
        lda #80h
        sta <FAC1
        lda #4
        sta <FAC1T
        lbsr fnorm
        clra                    ; cut to 24 bits (rounding could make 1.0)
        clrb
        std <FAC1+4
        std <FAC1+6
        sta <FAC1G
        rts
.mul:   fcb 00h, 19h, 66h, 0Dh  ; 1664525

; ---------------------------------------------------------------- constants
        org auto
        include "fb_const.inc"
