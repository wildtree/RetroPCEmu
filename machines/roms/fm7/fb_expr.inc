; F-BASIC: expressions, variables, arrays, strings (included by fbasic30.asm).
;
; FAC1 holds a number (FAC1T 2, 4, 8) or a string (FAC1T 3, FAC1+2 the address of
; its descriptor: length, address). Precedence (grammar manual 1.7.5), from the
; tightest: ^, unary -, * /, the yen sign, MOD, + -, the relations, NOT, AND, OR,
; XOR, IMP, EQV.
;
; A variable is: its type (2, 3, 4, 8; 80h + the type for a DEF FN), the length
; of its name, the name (16 characters at most), the value (a string: its
; descriptor; a DEF FN: the address of its definition). An array: the type, the
; name's length, the name, the size of the rest (2), the number of subscripts,
; each subscript's count (2), the elements (the first subscript changing
; fastest). Reading a variable that does not exist gives 0 or "" (it is made only
; when it is assigned), so the arrays do not move while an expression is worked
; out.

FNLINK  equ 0E7h            ; the DEF FN calls' saved parameters (a chain on the stack)
GCDONE  equ 0E9h            ; stralc: the garbage was collected already
ARGP    equ 031h            ; arr: the subscripts on the stack (2)
RDFLG   equ 0EAh            ; ptrget: only reading (a missing variable is 0)

; ---------------------------------------------------------------- the evaluator
        org auto
; Evaluate the expression at TP into FAC1
frmevl: ldb #1
; ... with the operators of precedence B and above
expr:   pshs b
        tfr s,d
        subd ARYEND
        cmpd #STKBUF
        lblo omerr
        lbsr unary
.lp:    lbsr chrgot
        cmpa #TK_PLUS
        blo .end
        cmpa #TK_GT
        bhs .rel
        suba #TK_PLUS
        ldx #.prec
        ldb a,x
        cmpb ,s
        blo .end
        ldx TP
        lda ,x
        pshs d
        lbsr chrget
        bra .push
.rel:   cmpa #TK_LT
        bhi .end
        ldb #7
        cmpb ,s
        blo .end
        clr OPMASK
.rl:    ldx TP
        lda ,x
        cmpa #TK_GT
        blo .rd
        cmpa #TK_LT
        bhi .rd
        suba #TK_GT
        ldx #.mask
        lda a,x
        ora OPMASK
        sta OPMASK
        lbsr chrget
        bra .rl
.rd:    lda OPMASK
        ldb #7
        pshs d
.push:  lbsr pushf
        ldb 11,s
        incb
        lbsr expr
        lbsr popf2
        puls d
        lbsr binop
        bra .lp
.end:   puls b,pc
.prec:  fcb 8, 8, 11, 11, 13, 5, 4, 3, 1, 2, 9, 10
.mask:  fcb 1, 2, 4

; A numeric / string expression
frmnum: lbsr frmevl
chknum: lda FAC1T
        cmpa #3
        lbeq tmerr
        rts
frmstr: lbsr frmevl
chkstr: lda FAC1T
        cmpa #3
        lbne tmerr
        rts

; An expression -> D (-32768..32767)
frmint: bsr frmnum
        lbra frcint

; An expression -> B (0-255), Illegal Function Call outside
frmbyt: bsr frmint
        tsta
        lbne fcerr
        rts

; An expression -> D (-32768..65535, the addresses)
frmadr: bsr frmnum
; FAC1 -> D: -32768..65535 (Overflow outside)
frcadr: lda FAC1T
        cmpa #2
        beq .i
        lda FAC1
        cmpa #90h
        blo .s
        bhi .ovf
        tst FAC1+8
        bmi .s
        ldx #C65536             ; 32768..65535: less 65536
        lbsr fsubx
.s:     lbra frcint
.i:     ldd FAC1+2
        rts
.ovf:   lbra overfl

; Unary minus, +, NOT, then a primary
        org auto
unary:  lbsr chrgot
        cmpa #TK_MINUS
        bne .p
        lbsr chrget
        ldb #12
        lbsr expr
        lbsr chknum
        lbra fneg
.p:     cmpa #TK_PLUS
        bne .n
        lbsr chrget
        ldb #12
        lbsr expr
        lbra chknum
.n:     cmpa #TK_NOT
        bne primary
        lbsr chrget
        ldb #7
        lbsr expr
        lbsr frcadr
        coma
        comb
        lbra givd

; A number, a string, a variable, a function or (an expression)
primary:
        lbsr chrgot
        lbeq moerr
        bcc .nn
        cmpa #TK_CON            ; a number in the text, or digits
        beq .con
        bra .num
.nn:    cmpa #'.'
        beq .num
        cmpa #'&'
        beq .num
        cmpa #'"'
        beq .str
        cmpa #'('
        beq .par
        cmpa #TK_FUNC
        lbeq func
        cmpa #TK_FN
        lbeq fncall
        cmpa #TK_USR
        lbeq usrfn
        cmpa #TK_ERL
        lbeq .erl
        cmpa #TK_ERR
        lbeq .err
        lbsr isalpha
        lbcs snerr
        lbsr ptrrd              ; a variable
        lda VALTYP
        sta FAC1T
        cmpa #3
        beq .sv
        lbra movfm
.sv:    stx FAC1+2
        rts
.num:   lbra fin
.con:   ldx TP                  ; a number in the text
        lbsr conint
        bcs .real
        stx TP
        lbsr givd
        lda ,x                  ; (a "%" after an integer)
        cmpa #'%'
        bne .cr
        leax 1,x
        stx TP
.cr:    rts
.real:  ldx TP
        ldb 1,x
        cmpb #4
        beq .r4
        cmpb #8
        lbne snerr
.r4:    stb FAC1T
        leax 2,x
        pshs x
        lbsr movfm
        puls x
        ldb FAC1T
        abx
        stx TP
        rts
.par:   lbsr chrget
        lbsr frmevl
        ldb #')'
        lbra synchr
.str:   ldx TP                  ; "..." : a temporary pointing at the text
        leax 1,x
        pshs x
        clrb
.sl:    lda ,x
        beq .se
        leax 1,x
        cmpa #'"'
        beq .se2
        incb
        bra .sl
.se2:   stx TP
        bra .mk
.se:    stx TP
.mk:    tfr b,a
        puls x
        lbsr strtmp
        lbra chrgot
.erl:   lbsr chrget
        ldd ERRLIN
        lbra givu
.err:   lbsr chrget
        ldb ERRNUM
        clra
        lbra givd

        org auto
; D (unsigned) -> FAC1: an integer below 32768, else single
givu:   lbsr givd
        tsta
        bpl .r
        lda #4
        lbsr itof
        ldx #C65536
        lbra faddx
.r:     rts

; FAC1 to the stack (93E8h): type, exponent, mantissa, sign (10 bytes)
        org auto
pushf:  puls y
        ldd FAC1+7
        pshs d
        ldd FAC1+5
        pshs d
        ldd FAC1+3
        pshs d
        ldd FAC1+1
        pshs d
        lda FAC1T
        ldb FAC1
        pshs d
        jmp ,y

; FAC2 from the stack (9411h)
popf2:  puls y
        puls d
        sta FAC2T
        stb FAC2
        puls d
        std FAC2+1
        puls d
        std FAC2+3
        puls d
        std FAC2+5
        puls d
        std FAC2+7
        clr FAC2G
        jmp ,y

; FAC1 from the stack
popf1:  puls y
        puls d
        sta FAC1T
        stb FAC1
        puls d
        std FAC1+1
        puls d
        std FAC1+3
        puls d
        std FAC1+5
        puls d
        std FAC1+7
        clr FAC1G
        jmp ,y


; ---------------------------------------------------------------- operators
        org auto
; FAC1 = FAC2 op FAC1. A = the operator's token, or 1-7 for the relations
; (bits: 1 >, 2 =, 4 <).
binop:  ldb FAC1T
        cmpb #3
        lbeq strop
        ldb FAC2T
        cmpb #3
        lbeq tmerr
        cmpa #8
        lblo nrel
        cmpa #TK_MOD
        lbhs idivmd
        cmpa #TK_AND
        lbhs logop
        cmpa #TK_POW
        lbeq fpow
        sta TMP5
        cmpa #TK_DIV
        bne .u
        lda FAC1T               ; /: at least single
        cmpa #2
        bne .u
        lda #4
        lbsr fcvt
.u:     lbsr unify
        lda FAC1T
        cmpa #2
        beq .int
.real:  lda TMP5
        cmpa #TK_PLUS
        lbeq fadd
        cmpa #TK_MINUS
        lbeq fsub
        cmpa #TK_MUL
        lbeq fmul
        lbra fdiv
.int:   lda TMP5
        cmpa #TK_MUL
        lbeq imul
        cmpa #TK_MINUS
        bne .add
        ldd FAC2+2
        subd FAC1+2
        bra .ch
.add:   ldd FAC2+2
        addd FAC1+2
.ch:    bvs .ov
        lbra givd
.ov:    bsr bothsg              ; Overflow: in single
        bra .real

; Both FAC to single
bothsg: lda #4
        lbsr fcvt
        lbsr fswap
        lda #4
        lbsr fcvt
        lbra fswap

; Both FAC to the type of the wider one
unify:  lda FAC1T
        cmpa FAC2T
        beq .r
        bhi .c2
        lda FAC2T               ; FAC1 to FAC2's
        lbra fcvt
.c2:    lbsr fswap              ; FAC2 to FAC1's
        lda FAC2T
        lbsr fcvt
        lbra fswap
.r:     rts

; Integers: FAC2 * FAC1 (single on Overflow)
imul:   lda FAC2+2
        eora FAC1+2
        sta SGNTMP
        ldd FAC2+2
        bpl .a
        coma
        comb
        addd #1
.a:     std TMP1
        ldd FAC1+2
        bpl .b
        coma
        comb
        addd #1
.b:     std TMP2
        lbsr umul16
        ldd ACC
        bne .ov
        ldd ACC+2
        tst SGNTMP
        bmi .neg
        cmpd #7FFFh
        bhi .ov
        lbra givd
.neg:   cmpd #8000h
        bhi .ov
        coma
        comb
        addd #1
        lbra givd
.ov:    bsr bothsg
        lbra fmul

        org auto
; ACC (4 bytes) = TMP1 * TMP2 (unsigned)
umul16: lda TMP1+1
        ldb TMP2+1
        mul
        std ACC+2
        lda TMP1                ; both below 256: that is all
        ora TMP2
        bne .w
        sta ACC
        sta ACC+1
        rts
.w:     lda TMP1
        ldb TMP2
        mul
        std ACC
        lda TMP1
        ldb TMP2+1
        mul
        addd ACC+1
        std ACC+1
        bcc .c1
        inc ACC
.c1:    lda TMP1+1
        ldb TMP2
        mul
        addd ACC+1
        std ACC+1
        bcc .c2
        inc ACC
.c2:    rts

; MOD and the yen sign: on integers (rounded), Division By Zero
idivmd: sta TMP5
        lbsr frcint
        pshs d                  ; (rounding a real uses TMP1 and TMP2)
        lbsr f2to1
        lbsr frcint
        std TMP1
        puls d
        std TMP2
        bne .nz
        ldb #11
        lbra error
.nz:    lda TMP1                ; the quotient's sign
        eora TMP2
        sta SGNTMP
        lda TMP1                ; the remainder's
        sta MN
        ldd TMP1
        bpl .a
        coma
        comb
        addd #1
        std TMP1
.a:     ldd TMP2
        bpl .b
        coma
        comb
        addd #1
        std TMP2
.b:     lbsr udiv16
        std TMP3                ; the remainder
        lda TMP5
        cmpa #TK_MOD
        beq .mod
        ldd TMP1
        tst SGNTMP
        bpl .qp
        coma
        comb
        addd #1
        lbra givd
.qp:    cmpd #7FFFh
        lbhi overfl
        lbra givd
.mod:   ldd TMP3
        tst MN
        bpl .mp
        coma
        comb
        addd #1
.mp:    lbra givd

; TMP1 = TMP1 / TMP2, D = the remainder (unsigned)
udiv16: ldb #16
        stb CNT1
        clra
        clrb
.l:     lsl TMP1+1
        rol TMP1
        rolb
        rola
        cmpd TMP2
        blo .n
        subd TMP2
        inc TMP1+1
.n:     dec CNT1
        bne .l
        rts

        org auto
; AND OR XOR EQV IMP on 16 bits (-32768..65535)
logop:  pshs a
        lbsr frcadr
        std TMP3
        lbsr f2to1
        lbsr frcadr
        tfr d,x                 ; (TFR keeps the flags)
        puls a
        cmpa #TK_AND
        bne .or
        tfr x,d
        anda TMP3
        andb TMP3+1
        lbra givd
.or:    cmpa #TK_OR
        bne .xor
        tfr x,d
        ora TMP3
        orb TMP3+1
        lbra givd
.xor:   cmpa #TK_XOR
        bne .eqv
        tfr x,d
        eora TMP3
        eorb TMP3+1
        lbra givd
.eqv:   cmpa #TK_EQV
        tfr x,d
        bne .imp
        eora TMP3
        eorb TMP3+1
        coma
        comb
        lbra givd
.imp:   coma                    ; IMP: NOT left OR right
        comb
        ora TMP3
        orb TMP3+1
        lbra givd

; Numbers compared: A = the relation bits
nrel:   pshs a
        lbsr unify
        lda FAC1T
        cmpa #2
        bne .real
        ldd FAC2+2
        cmpd FAC1+2
        blt .lt
        beq .eq
.gt:    lda #1
        bra .res
.lt:    lda #4
        bra .res
.eq:    lda #2
        bra .res
.real:  lbsr fcmp               ; B = sign(FAC1 - FAC2)
        tstb
        beq .eq
        bmi .gt
        bra .lt
.res:   anda ,s+
; A = 0: false (0), else true (-1)
truth:  tsta
        beq .f
        ldd #0FFFFh
        lbra givd
.f:     clra
        clrb
        lbra givd

        org auto
; FAC2 ^ FAC1
fpow:   lbsr fswap              ; the base to the stack
        lbsr pushf
        lbsr fswap
        lda FAC1T
        cmpa #2
        beq .ip
        lbsr pushf              ; an integral exponent?
        lbsr ffix
        lbsr popf2
        lbsr fcmp
        lbsr f2to1
        tstb
        lbne .rp
        lda FAC1
        cmpa #8Fh               ; below 2^15
        lbhi .rp
        lda FAC1T
        sta MI                  ; the result's type at least this
        lbsr frcint
        bra .ip2
.ip:    lda #4
        sta MI
        ldd FAC1+2
.ip2:   std TMP6                ; the exponent
        sta MJ                  ; its sign
        bpl .p0
        coma
        comb
        addd #1
        std TMP6
.p0:    lbsr popf2              ; the base
.p:     lda FAC2T               ; the type: the widest of single, the base's, MI
        cmpa #4
        bhs .t1
        lda #4
.t1:    cmpa MI
        bhs .t2
        lda MI
.t2:    sta NUMTYP
        lbsr f2to1
        lda NUMTYP
        lbsr fcvt
        ldx #FT1                ; the base
        lbsr movmf
        ldx #CONE               ; the result
        lbsr movfc
        ldx #FT2
        lbsr movmf
.lp:    lsr TMP6
        ror TMP6+1
        bcc .sq
        ldx #FT2
        lbsr movfm
        ldx #FT1
        lbsr fmulx
        ldx #FT2
        lbsr movmf
.sq:    ldd TMP6
        beq .done
        ldx #FT1
        lbsr movfm
        ldx #FT1
        lbsr fmulx
        ldx #FT1
        lbsr movmf
        bra .lp
.done:  ldx #FT2
        lbsr movfm
        tst MJ
        bpl .r
        ldx #CONE               ; 1 / the result
        lbsr movf2c
        lbra fdiv
.r:     rts
.rp:    lbsr popf2              ; a real exponent: EXP(e * LOG(b))
        lda FAC2
        bne .nz
        tst FAC1+8              ; 0 ^ positive = 0
        lbmi fcerr
        lbra fzero
.nz:    tst FAC2+8
        lbmi fcerr
        lbsr pushf
        lbsr f2to1
        lbsr flog
        lbsr popf2
        lbsr unify
        lbsr fmul
        lbra fexp

; ---------------------------------------------------------------- string operators
        org auto
; FAC2 op FAC1 for strings: + or the relations
strop:  ldb FAC2T
        cmpb #3
        lbne tmerr
        cmpa #TK_PLUS
        beq strcat
        cmpa #8
        lbhs tmerr
        pshs a
        ldx FAC1+2              ; the right one first (the top temporary)
        lbsr frestx
        sta CNT2
        stx TMP2
        ldx FAC2+2
        lbsr frestx
        sta CNT1
        stx TMP1
        ldx TMP1
        ldu TMP2
.l:     tst CNT1
        beq .e1
        tst CNT2
        beq .gt
        lda ,x+
        cmpa ,u+
        blo .lt
        bhi .gt
        dec CNT1
        dec CNT2
        bra .l
.e1:    tst CNT2
        bne .lt
        lda #2
        bra .r
.gt:    lda #1
        bra .r
.lt:    lda #4
.r:     anda ,s+
        lbra truth

; FAC2 + FAC1 (strings)
strcat: ldx FAC2+2
        lda ,x
        ldx FAC1+2
        adda ,x
        lbcs lserr
        sta STRDSC
        tfr a,b
        lbsr stralc
        stx STRDSC+1
        tfr x,u
        ldx FAC2+2
        bsr .cp
        ldx FAC1+2
        bsr .cp
        ldx FAC1+2
        lbsr tmpfre
        ldx FAC2+2
        lbsr tmpfre
        lda STRDSC
        ldx STRDSC+1
        lbra strtmp
.cp:    ldb ,x
        beq .r
        ldx 1,x
.c:     lda ,x+
        sta ,u+
        decb
        bne .c
.r:     rts

; ---------------------------------------------------------------- strings
        org auto
; A temporary descriptor for A characters at X: FAC1 is the string
strtmp: ldu TEMPPT
        cmpu #TEMPEND
        lbhs sterr
        sta ,u
        stx 1,u
        stu FAC1+2
        leau 3,u
        stu TEMPPT
        lda #3
        sta FAC1T
        rts

; FAC1's string: A = its length, X = its characters. A temporary is freed (and its
; space if it was the last allocated): use the characters before allocating.
frestr: lbsr chkstr
        ldx FAC1+2
; ... the descriptor at X
frestx: cmpx #TEMPST
        blo .keep
        cmpx #TEMPEND
        bhs .keep
        leau 3,x
        cmpu TEMPPT
        bne .keep
        stx TEMPPT
        ldd 1,x
        subd #1
        cmpd FRETOP
        bne .keep
        ldb ,x
        clra
        addd FRETOP
        std FRETOP
.keep:  lda ,x
        ldx 1,x
        rts

; Free the temporary descriptor X if it is the last one (its space stays)
tmpfre: cmpx #TEMPST
        blo .r
        leau 3,x
        cmpu TEMPPT
        bne .r
        stx TEMPPT
.r:     rts

; B bytes of string space: X = their address. Garbage collection when it is full,
; then Out of String Space.
stralc: clr GCDONE
.try:   pshs b
        clra
        pshs d
        ldd FRETOP
        subd ,s++
        addd #1
        cmpd STRBOT
        blo .gc
        tfr d,x
        subd #1
        std FRETOP
        puls b,pc
.gc:    puls b
        tst GCDONE
        lbne oserr
        inc GCDONE
        pshs b                  ; (garbag loses B)
        lbsr garbag
        puls b
        bra .try

; A copy of A characters at X as a new temporary
makstr: pshs a,x
        tfr a,b
        bsr stralc
        stx STRDSC+1
        tfr x,u
        puls a,x
        sta STRDSC
        tsta
        beq .e
.c:     ldb ,x+
        stb ,u+
        deca
        bne .c
.e:     lda STRDSC
        ldx STRDSC+1
        lbra strtmp

; B characters A as a new temporary
strfil: pshs a,b
        bsr stralc
        puls a,b
        pshs b
        pshs x
        tstb
        beq .e
.c:     sta ,x+
        decb
        bne .c
.e:     puls x
        puls a
        lbra strtmp

        org auto
; Garbage collection: the strings in use are moved up to MEMTOP, the highest
; first
garbag: ldd MEMTOP
        addd #1
        std GCTOP
        std GCLIM
.pass:  clra
        clrb
        std GCBEST
        std GCBADR
        ldx VARTAB              ; the simple variables
.v:     cmpx ARYTAB
        bhs .ar
        lda ,x
        ldb 1,x
        leax 2,x
        abx
        pshs a
        cmpa #3
        bne .vn
        tfr x,y
        lbsr .chk
.vn:    puls a
        lbsr vsize
        abx
        bra .v
.ar:    ldx ARYTAB              ; the arrays
.al:    cmpx ARYEND
        bhs .tm
        lda ,x
        sta CNT2
        ldb 1,x
        leax 2,x
        abx
        ldd ,x++
        leau d,x                ; the next array
        lda CNT2
        cmpa #3
        bne .an
        ldb ,x+                 ; the elements
        lslb
        abx
.ae:    pshs u
        cmpx ,s++
        bhs .an
        tfr x,y
        bsr .chk
        leax 3,x
        bra .ae
.an:    tfr u,x
        bra .al
.tm:    ldx #TEMPST             ; the temporaries
.t:     cmpx TEMPPT
        bhs .fn
        tfr x,y
        bsr .chk
        leax 3,x
        bra .t
.fn:    ldx FNLINK              ; the DEF FN parameters saved
.f:     beq .mv
        lda 4,x
        cmpa #3
        bne .fx
        leay 5,x
        bsr .chk
.fx:    ldx ,x
        bra .f
.mv:    ldy GCBEST
        beq .done
        ldb ,y                  ; move it up below GCTOP
        clra
        pshs d
        ldd GCTOP
        subd ,s
        std GCTOP
        tfr d,u
        ldx GCBADR
        stx GCLIM
        stu 1,y
        puls d
        leax d,x
        leau d,u
.c:     lda ,-x
        sta ,-u
        decb
        bne .c
        lbra .pass
.done:  ldd GCTOP
        subd #1
        std FRETOP
        rts
.chk:   lda ,y                  ; the descriptor at Y: the best so far?
        beq .cr
        ldd 1,y
        cmpd STRBOT
        blo .cr
        cmpd GCLIM
        bhs .cr
        cmpd GCBADR
        blo .cr
        std GCBADR
        sty GCBEST
.cr:    rts

        org auto
; The size of a value of type A: B
vsize:  tfr a,b
        cmpb #80h
        blo .r
        ldb #2
.r:     rts

zero8:  fcb 0,0,0,0,0,0,0,0

; ---------------------------------------------------------------- variables
        org auto
; The name at TP -> NAME, NAMLEN (16 characters kept), VALTYP (its type character
; or DEFTBL); TP after it
getnam: lbsr chrgot
        lbsr isalpha
        lbcs snerr
        sta TMP5
        ldx TP
        ldu #NAME
        clrb
.l:     lda ,x                  ; A-Z, 0-9
        cmpa #'A'
        blo .d
        cmpa #'Z'
        bls .c
        bra .end
.d:     cmpa #'0'
        blo .end
        cmpa #'9'
        bhi .end
.c:     cmpb #16
        bhs .s
        sta ,u+
        incb
.s:     leax 1,x
        bra .l
.end:   stb NAMLEN
        ldb #2
        cmpa #'%'
        beq .t
        ldb #3
        cmpa #'$'
        beq .t
        ldb #4
        cmpa #'!'
        beq .t
        ldb #8
        cmpa #'#'
        beq .t
        ldb TMP5
        subb #'A'
        ldu #DEFTBL
        ldb b,u
        bra .t2
.t:     leax 1,x
.t2:    stb VALTYP
        stx TP
        rts

; The variable at TP: X = its value, VALTYP its type, TP after it. ptrget makes
; it if it is not there yet; ptrrd gives the zeros for one that is not.
ptrrd:  lda #1
        sta RDFLG
        bra ptr0
ptrget: clr RDFLG
ptr0:   bsr getnam
        lbsr chrgot
        cmpa #'('
        bne .sim
        tst SUBFLG
        lbeq arr
.sim:   bsr vfind
        bcc .r
        tst RDFLG
        lbeq vnew
        ldx #zero8
.r:     rts

; The simple variable NAME (VALTYP): X = its value, carry set if there is none.
; The two entries last found for names like it are tried first (VCACHE).
vfind:  bsr vcent
        ldy ,x
        bsr .try
        beq .hit2
        ldy 2,x
        bsr .try
        beq .hit2
        ldy VARTAB
.f:     cmpy ARYTAB
        bhs .no
        ldd 1,y                 ; the name's length and first character at once
        cmpd NAMLEN             ; (NAME follows NAMLEN)
        bne .nx
        bsr .cmp
        beq .hit
.nx:    ldd ,y                  ; past the name and the value (vsize)
        leay 2,y
        leay b,y
        tsta
        bmi .w
        leay a,y
        bra .f
.w:     leay 2,y
        bra .f
.hit:   ldd ,x                  ; the first of the two now
        std 2,x
        sty ,x
.hit2:  tfr u,x
        andcc #0FEh
        rts
.no:    orcc #01h
        rts
; Z set if Y is one of the entries and NAME's (VALTYP); U = its value
.try:   cmpy VARTAB
        blo .nz
        cmpy ARYTAB
        bhs .nz
.cmp:   ldd 1,y
        cmpd NAMLEN
        bne .r
        lda ,y
        cmpa VALTYP
        bne .r
        ldb NAMLEN
        leau 3,y
        pshs x
        ldx #NAME+1
.c:     decb                    ; the rest of the name
        beq .ok
        lda ,u+
        cmpa ,x+
        beq .c
.ok:    puls x,pc
.nz:    andcc #0FBh
.r:     rts
; X = NAME's two places in VCACHE: by its first and last characters and length
vcent:  ldx #NAME-1
        ldb NAMLEN
        lda b,x
        adda NAME
        adda NAMLEN
        anda #0Fh
        lsla
        lsla
        ldx #VCACHE
        leax a,x
        rts
        org auto
; VCACHE emptied (the variables were cleared or the text moved). D, X lost.
vcclr:  ldx #VCACHE
        clra
        clrb
.l:     std ,x++
        cmpx #VCACHE+64
        blo .l
        rts

        org auto
; Make the simple variable NAME (VALTYP), 0: X = its value. The arrays move up.
vnew:   lda VALTYP
        lbsr vsize
        addb NAMLEN
        addb #2
        clra
        std TMP6
        addd ARYEND
        lbsr chkmem
        ldd ARYTAB
        addd TMP6
        tfr d,u
        ldd ARYEND
        subd ARYTAB
        ldx ARYTAB
        lbsr bmove
        ldx ARYTAB
        lda VALTYP
        sta ,x+
        ldb NAMLEN
        stb ,x+
        ldu #NAME
.n:     lda ,u+
        sta ,x+
        decb
        bne .n
        lda VALTYP
        lbsr vsize
        pshs x
.z:     clr ,x+
        decb
        bne .z
        ldd ARYTAB
        addd TMP6
        std ARYTAB
        ldd ARYEND
        addd TMP6
        std ARYEND
        puls x,pc

; An array element: NAME (VALTYP) and the subscripts at TP ("("). Made with 11
; elements a subscript if it is not there, or with DIMFLG from the subscripts.
        org auto
arr:    lda DIMFLG
        ldb ARGCNT
        pshs d
        ldd NAME+12             ; the name, while the subscripts are worked out
        ldx NAME+14
        pshs x,d
        ldd NAME+8
        ldx NAME+10
        pshs x,d
        ldd NAME+4
        ldx NAME+6
        pshs x,d
        ldd NAME
        ldx NAME+2
        pshs x,d
        lda NAMLEN
        ldb VALTYP
        pshs d
        clr ARGCNT
        clr DIMFLG
.sub:   lbsr chrget
        lbsr frmint
        tsta
        lbmi fcerr
        pshs d
        inc ARGCNT
        lbsr chrgot
        cmpa #','
        beq .sub
        ldb #')'
        lbsr synchr
        tfr s,x                 ; the name back
        ldb ARGCNT
        lslb
        abx
        ldd ,x++
        sta NAMLEN
        stb VALTYP
        ldd ,x++
        std NAME
        ldd ,x++
        std NAME+2
        ldd ,x++
        std NAME+4
        ldd ,x++
        std NAME+6
        ldd ,x++
        std NAME+8
        ldd ,x++
        std NAME+10
        ldd ,x++
        std NAME+12
        ldd ,x++
        std NAME+14
        lda ,x
        sta DIMFLG
        sts ARGP                ; the subscripts: sub(n) at ,s
        ldx ARYTAB
.f:     cmpx ARYEND
        bhs .new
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
        tst DIMFLG
        lbne dderr
        tfr u,x
        lbra .have
.nx:    ldb 1,x
        leax 2,x
        abx
        ldd ,x++
        leax d,x
        bra .f
        ; a new array at ARYEND
.new:   ldd #1                  ; the elements: the counts multiplied
        std TMP2
        ldb ARGCNT
        stb CNT2
        ldu ARGP
.cnt:   ldd ,u++
        tst DIMFLG
        bne .dm
        cmpd #10
        lbhi bserr
        ldd #10
.dm:    addd #1
        std TMP1
        lbsr umul16
        ldd ACC
        lbne omerr
        ldd ACC+2
        lbmi omerr
        std TMP2
        dec CNT2
        bne .cnt
        lda VALTYP              ; the bytes of the elements
        lbsr vsize
        clra
        std TMP1
        lbsr umul16
        ldd ACC
        lbne omerr
        ldd ACC+2
        lbmi omerr
        std TMP2
        ldb ARGCNT              ; the size field: 1 + 2n + the elements
        lslb
        incb
        clra
        addd TMP2
        std TMP2
        ldb NAMLEN              ; the whole: + 4 + the name
        addb #4
        clra
        addd TMP2
        addd ARYEND
        lbcs omerr
        lbsr chkmem
        ldx ARYEND
        std ARYEND
        lda VALTYP
        sta ,x+
        ldb NAMLEN
        stb ,x+
        ldu #NAME
.wn:    lda ,u+
        sta ,x+
        decb
        bne .wn
        pshs x                  ; the size field
        ldd TMP2
        std ,x++
        ldb ARGCNT
        stb ,x+
        ldu ARGP                ; the counts: sub(1) first (deepest)
        ldb ARGCNT
        lslb
        leau b,u
.wd:    ldd ,--u
        tst DIMFLG
        bne .wd2
        ldd #10
.wd2:   addd #1
        std ,x++
        cmpu ARGP
        bne .wd
.zr:    cmpx ARYEND             ; the elements: 0
        bhs .zd
        clr ,x+
        bra .zr
.zd:    puls x
        tst DIMFLG
        bne .end
        ; X at the size field: the element's address
.have:  ldb 2,x
        cmpb ARGCNT
        lbne bserr
        leay 3,x                ; d(1)
        pshs x
        ldb ARGCNT
        decb
        lslb
        leay b,y                ; d(n)
        ldu ARGP
        clra
        clrb
        std TMP2                ; the offset
        ldb ARGCNT
        stb CNT2
.of:    ldd TMP2                ; offset * d(i) + sub(i)
        std TMP1
        ldd ,y
        std TMP2
        lbsr umul16
        ldd ,u++
        cmpd ,y
        lbhs bserr
        addd ACC+2
        std TMP2
        leay -2,y
        dec CNT2
        bne .of
        puls x
        ldb ARGCNT
        lslb
        abx
        leax 3,x                ; the first element
        lda VALTYP
        lbsr vsize
        clra
        std TMP1
        lbsr umul16
        ldd ACC+2
        leax d,x
.end:   lds ARGP                ; drop the subscripts and the name
        ldb ARGCNT
        lslb
        leas b,s
        leas 18,s
        puls d
        sta DIMFLG
        stb ARGCNT
        rts

; ---------------------------------------------------------------- assignment
        org auto
; FAC1 to the variable at FORPNT of type LETTYP
letv:   lda LETTYP
        cmpa #3
        beq .str
        lbsr chknum
        lda LETTYP
        lbsr fcvt
        ldx FORPNT
        lbra movmf
.str:   lbsr chkstr
        ldx FAC1+2
        ldd 1,x                 ; in the program text (a literal, a DATA item):
        cmpd TXTTAB             ; the variable points there, as in F-BASIC, and
        blo .sp                 ; takes no string space (the text changes only
        cmpd VARTAB             ; with the variables cleared)
        blo .take
.sp:    cmpx #TEMPST            ; a temporary in the string space: taken
        blo .copy
        cmpx #TEMPEND
        bhs .copy
        cmpd STRBOT
        blo .copy
        cmpd MEMTOP
        bhi .copy
.take:  ldu FORPNT
        lda ,x
        sta ,u
        ldd 1,x
        std 1,u
        lbra tmpfre
.copy:  ldb ,x                  ; else a copy
        lbsr stralc
        stx STRDSC+1
        tfr x,u
        ldx FAC1+2
        ldb ,x
        stb STRDSC
        beq .e
        ldx 1,x
.c:     lda ,x+
        sta ,u+
        decb
        bne .c
.e:     ldx FAC1+2
        lbsr tmpfre
        ldu FORPNT
        lda STRDSC
        sta ,u
        ldd STRDSC+1
        std 1,u
        rts

; FAC1's string as a temporary of its own (a copy if it is a variable's)
tmpown: ldx FAC1+2
        cmpx #TEMPST
        blo .cp
        cmpx #TEMPEND
        blo .r
.cp:    lda ,x
        ldx 1,x
        lbra makstr
.r:     rts

; ---------------------------------------------------------------- functions
        org auto
; FFh xx: the function's routine, with TP at the character after the token
func:   ldx TP
        ldb 1,x
        leax 1,x
        stx TP
        cmpb #FN_LAST
        lbhi snerr
        cmpb #FN_DSK1
        blo .rom
        cmpb #FN_DSK9
        bls .dsk
.rom:   subb #80h
        lblo snerr
        clra
        lslb
        rola
        ldx #fntab
        ldx d,x
.go:    pshs x
        lbra chrget
.dsk:   tst DSKFNN              ; the disk BASIC's (Syntax Error in ROM mode)
        lbeq snerr
        subb #FN_DSK1
        lslb
        ldx DSKFNJ
        ldx b,x
        bra .go

        org auto
fntab:  fdb f_sgn, f_int, f_abs, f_fre, f_pos, f_sqr, f_log, f_exp      ; 80
        fdb f_cos, f_sin, f_tan, f_atn, f_peek, f_len, f_str, f_val     ; 88
        fdb f_asc, f_chr, f_cint, f_csng, f_cdbl, f_fix, f_space, f_hex ; 90
        fdb f_oct, f_lof, f_eof, f_pen, f_left, f_right, f_mid, f_instr ; 98
        fdb f_scrn, f_anp, f_varp, f_strg, f_rnd, f_inkey, f_input, f_csrl ; A0
        fdb f_point, f_time, f_date, snerr, snerr, snerr, snerr, snerr  ; A8
        fdb snerr, snerr, snerr, snerr, f_lpos                          ; B0

; "(" expression ")"
parn:   ldb #'('
        lbsr synchr
        lbsr frmevl
        ldb #')'
        lbra synchr
parnum: bsr parn
        lbra chknum

f_sgn:  bsr parnum
        lbsr fsign
        sex
        lbra givd
f_int:  bsr parnum
        lbra fint
f_abs:  bsr parnum
        lbsr fsign
        tstb
        lbmi fneg
        rts
f_sqr:  bsr parnum
        lbra fsqr
f_log:  bsr parnum
        lbra flog
f_exp:  bsr parnum
        lbra fexp
f_cos:  bsr parnum
        lbra fcos
f_sin:  bsr parnum
        lbra fsin
f_tan:  bsr parnum
        lbra ftan
f_atn:  bsr parnum
        lbra fatn
f_cint: bsr parnum
        lbra toint
f_csng: bsr parnum
        lbra tosng
f_cdbl: bsr parnum
        lbra todbl
f_fix:  bsr parnum
        lbra ffix
f_fre:  bsr parn
        lda FAC1T
        cmpa #3
        bne .m
        lbsr frestr
        lbsr garbag
        ldd FRETOP
        subd STRBOT
        addd #1
        lbra givu
.m:     tfr s,d
        subd ARYEND
        lbra givu
        org auto
f_pos:  lbsr parn
        lbra poscol
        fcb 0, 0, 0             ; (the block's size as it was: the others stay put)
f_lpos: lbsr parn
        clra
        clrb
        lbra givd
f_pen:  lbsr parn
        clra
        clrb
        lbra givd
f_anp:  lbsr parn
        ldd #255
        lbra givd
f_peek: lbsr parnum
        lbsr frcadr
        tfr d,x
        ldb ,x
        clra
        lbra givd
f_len:  lbsr parn
        lbsr frestr
        tfr a,b
        clra
        lbra givd
f_asc:  lbsr parn
        lbsr frestr
        tsta
        lbeq fcerr
        ldb ,x
        clra
        lbra givd
f_chr:  lbsr parnum
        lbsr frcint
        tsta
        lbne fcerr
        stb FBUF
        lda #1
        ldx #FBUF
        lbra makstr
f_str:  lbsr parnum
        lbsr fout
.l:     lda #0                  ; its length
        ldx #FBUF
.c:     tst ,x+
        beq .e
        inca
        bra .c
.e:     ldx #FBUF
        lbra makstr
f_space:
        lbsr parnum
        lbsr frcint
        tsta
        lbne fcerr
        lda #' '
        lbra strfil
        org auto
f_val:  lbsr parn
        lbsr frestr
        ldu #FBUF               ; a copy with a 0 after it (31 characters)
        cmpa #31
        bls .n
        lda #31
.n:     tsta
        beq .e
.c:     ldb ,x+
        stb ,u+
        deca
        bne .c
.e:     clr ,u
        ldx #FBUF
; The number at X (spaces, a sign) -> FAC1 (VAL, INPUT, READ). X after it.
valnum: ldd TP
        pshs d
        clr SGNTMP
.sp:    lda ,x
        cmpa #' '
        bne .s
        leax 1,x
        bra .sp
.s:     cmpa #'+'
        beq .p
        cmpa #'-'
        bne .f
        com SGNTMP
.p:     leax 1,x
.f:     stx TP
        lda SGNTMP
        pshs a
        lda ,x                  ; nothing that is a number: 0
        cmpa #'&'
        beq .num
        cmpa #'.'
        beq .num
        lbsr isdigit
        bcc .num
        clra
        clrb
        lbsr givd
        bra .sg
.num:   lbsr fin
.sg:    puls a
        tsta
        beq .r
        lbsr fneg
.r:     ldx TP
        puls d
        std TP
        rts

; HEX$ / OCT$
f_hex:  ldb #4
        bra hexoct
f_oct:  ldb #3
hexoct: pshs b
        lbsr parnum
        lbsr frcadr
        std TMP1
        ldu #FBUF+16            ; the digits backwards
        clr ,-u
.l:     ldb TMP1+1
        andb #0Fh
        lda ,s
        cmpa #3
        bne .h
        andb #07h
.h:     addb #'0'
        cmpb #'9'
        bls .d
        addb #7
.d:     stb ,-u
        lda ,s                  ; shift 4 or 3 bits
.sh:    lsr TMP1
        ror TMP1+1
        deca
        bne .sh
        ldd TMP1
        bne .l
        leas 1,s
        tfr u,x
        clra
.n:     tst ,u+
        beq .e
        inca
        bra .n
.e:     lbra makstr

        org auto
; LEFT$ / RIGHT$ / MID$: "(" string "," n ...
sarg:   ldb #'('
        lbsr synchr
        lbsr frmstr
        puls y
        ldx FAC1+2
        pshs x
        pshs y
        ldb #','
        lbsr synchr
        lbsr frmint
        tsta
        lbne fcerr
        rts
f_left: bsr sarg
        pshs b
        ldb #')'
        lbsr synchr
        puls b
        puls x
        cmpb ,x
        bls .k
        ldb ,x
.k:     clra
        lbra substr
f_right:
        bsr sarg
        pshs b
        ldb #')'
        lbsr synchr
        puls b
        puls x
        cmpb ,x
        bls .k
        ldb ,x
.k:     lda ,x
        pshs b
        suba ,s+
        lbra substr
f_mid:  bsr sarg
        tstb
        lbeq fcerr
        decb
        pshs b                  ; the start
        ldb #0FFh
        lbsr chrgot
        cmpa #','
        bne .nn
        lbsr chrget
        lbsr frmint
        tsta
        lbne fcerr
.nn:    pshs b
        ldb #')'
        lbsr synchr
        puls a,b                ; A = count, B = start
        exg a,b
        puls x
        cmpa ,x
        bhs .z
        pshs a
        lda ,x
        suba ,s
        pshs a                  ; what is left after the start
        cmpb ,s+
        bls .k
        ldb -1,s
.k:     puls a
        lbra substr
.z:     clrb
        lbra substr

; B characters from A of the string with the descriptor X, as a new temporary
substr: pshs x,d
        lbsr stralc
        stx STRDSC+1
        tfr x,u
        ldy 2,s
        ldx 1,y
        ldb ,s
        abx
        ldb 1,s
        stb STRDSC
        beq .e
.c:     lda ,x+
        sta ,u+
        decb
        bne .c
.e:     ldx 2,s
        lbsr tmpfre
        leas 4,s
        lda STRDSC
        ldx STRDSC+1
        lbra strtmp

        org auto
; INSTR([n,] a$, b$)
f_instr:
        ldb #'('
        lbsr synchr
        lbsr frmevl
        ldb #1
        lda FAC1T
        cmpa #3
        beq .s1
        lbsr frcint
        tsta
        lbne fcerr
        tstb
        lbeq fcerr
        pshs b
        ldb #','
        lbsr synchr
        lbsr frmstr
        puls b
.s1:    pshs b
        ldd FAC1+2
        pshs d
        ldb #','
        lbsr synchr
        lbsr frmstr
        ldb #')'
        lbsr synchr
        ldx FAC1+2              ; b$
        lbsr frestx
        sta CNT2
        stx TMP2
        puls x                  ; a$
        lbsr frestx
        sta CNT1
        stx TMP1
        puls b                  ; the start (1-)
        stb MN
        tst CNT2                ; looking for "": found at the start
        beq .yes
.l:     lda CNT1                ; does b$ fit from MN?
        suba MN
        inca
        blo .no
        cmpa CNT2
        blo .no
        ldx TMP1
        ldb MN
        decb
        abx
        ldu TMP2
        ldb CNT2
        beq .yes
.c:     lda ,x+
        cmpa ,u+
        bne .nx
        decb
        bne .c
.yes:   ldb MN
        clra
        lbra givd
.nx:    inc MN
        bne .l
.no:    clra
        clrb
        lbra givd

; STRING$(n, c / c$)
f_strg: ldb #'('
        lbsr synchr
        lbsr frmint
        tsta
        lbne fcerr
        pshs b
        ldb #','
        lbsr synchr
        lbsr frmevl
        lda FAC1T
        cmpa #3
        bne .n
        lbsr frestr
        tsta
        lbeq fcerr
        lda ,x
        bra .c
.n:     lbsr frcint
        tsta
        lbne fcerr
        tfr b,a
.c:     pshs a
        ldb #')'
        lbsr synchr
        puls a,b
        lbra strfil

        org auto
; RND[(x)]
f_rnd:  cmpa #'('
        beq .a
        ldd #1
        lbsr givd
        lbra frnd
.a:     lbsr parnum
        lbra frnd

; INKEY$
f_inkey:
        lbsr keyget
        bcs .none
        sta FBUF
        lda #1
        ldx #FBUF
        lbra makstr
.none:  clra
        lbra strtmp

; INPUT$(n[, [#]file]): n keys, or n characters of the file
f_input:
        ldb #'$'
        lbsr synchr
        ldb #'('
        lbsr synchr
        lbsr frmbyt
        clra
        pshs d                  ; +0 from a file, +1 the count
        lbsr chrgot
        cmpa #','
        bne .cl
        lbsr chrget
        cmpa #'#'
        bne .n
        lbsr chrget
.n:     lbsr frmbyt
        lbsr fseli
        inc ,s
.cl:    ldb #')'
        lbsr synchr
        ldb 1,s
        lbsr stralc
        ldb 1,s
        pshs x
        tstb
        beq .e
.k:     tst 2,s
        beq .ky
        lbsr fgetc
        bra .st
.ky:    lbsr keyin
.st:    sta ,x+
        decb
        bne .k
.e:     clr INPDEV
        puls x
        puls d
        tfr b,a
        lbra strtmp

; VARPTR(variable)
f_varp: ldb #'('
        lbsr synchr
        lbsr ptrrd
        cmpx #zero8
        lbeq fcerr
        pshs x
        ldb #')'
        lbsr synchr
        puls d
        lbra givu

; CSRLIN: the cursor's line (GBADR)
f_csrl: lda #0Ah
        sta SUBBUF+2
        ldb #3
        lbsr subcmd
        ldb SUBBUF+4
        clra
        lbra givd

        org auto
; SCREEN(x, y): the character there (GCBLK1)
f_scrn: ldb #'('
        lbsr synchr
        lbsr frmint
        pshs b
        ldb #','
        lbsr synchr
        lbsr frmint
        pshs b
        ldb #')'
        lbsr synchr
        puls a,b
        stb SUBBUF+3
        stb SUBBUF+5
        sta SUBBUF+4
        sta SUBBUF+6
        lda #06h
        sta SUBBUF+2
        ldb #7
        lbsr subcmd
        tsta
        lbne fcerr
        ldb SUBBUF+4
        clra
        lbra givd

; POINT(x, y): not available (0)

        org auto
; TIME$: the sub system's clock, "hh:mm:ss"
f_time: cmpa #'$'
        beq .s
        lbsr clkget             ; TIME: seconds since 00:00:00 (up to 86399)
        lda ,x
        ldb #60
        mul
        addb 1,x
        adca #0
        std FT1                 ; minutes
        clr FT1+4
        lda FT1+1
        ldb #60
        mul
        std FT1+5
        lda FT1
        ldb #60
        mul
        addd FT1+4
        std FT1+4               ; FT1+4..6: 24 bits
        ldb 2,x
        clra
        addd FT1+5
        std FT1+5
        bcc .h
        inc FT1+4
.h:     lsr FT1+4               ; halved to fit 16 bits, then doubled as a real
        ror FT1+5
        ror FT1+6
        pshs cc
        ldd FT1+5
        lbsr givu
        lbsr tosng
        lbsr f1to2
        lbsr fadd
        puls cc
        bcc .r
        ldx #CONE
        lbra faddx
.r:     rts
.s:     lbsr chrget
        lda #3Eh
        sta SUBBUF+2
        ldb #3
        lbsr subcmd
        ldx #SUBBUF+5
        ldu #FBUF
        ldb #3
.l:     lda ,x+
        pshs b
        lbsr bin2d
        puls b
        decb
        beq .e
        lda #':'
        sta ,u+
        bra .l
.e:     lda #8
        ldx #FBUF
        lbra makstr

        org auto
; DATE$: "yy/mm/dd" (kept at 02FAh)
f_date: lbsr rtcdat             ; (from the clock, if any)
        cmpa #'$'
        beq datstr
datday: ldx #02FAh              ; DATE: the day of the year (1 January: 1)
        lbsr .n
        pshs b                  ; the year
        lbsr .n
        decb                    ; the month - 1
        bpl .m
        clrb
.m:     cmpb #11
        bls .m2
        ldb #11
.m2:    pshs b
        lbsr .n                 ; the day
        clra
        pshs d
        ldb 2,s
        ldx #.cum
        lslb
        ldd b,x
        addd ,s++
        pshs a                  ; after February in a leap year: one more
        lda 1,s
        cmpa #2
        puls a
        leas 1,s
        blo .nl
        pshs d
        lda 2,s
        anda #3
        puls d
        bne .nl
        addd #1
.nl:    leas 1,s
        lbra givd
.n:     lda ,x+                 ; two digits -> B
        ldb #10
        mul
        addb ,x+
        rts
.cum:   fdb 0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334
datstr: lbsr chrget
        ldx #02FAh
        ldu #FBUF
        ldb #3
.l:     lda ,x+
        ora #30h
        sta ,u+
        lda ,x+
        ora #30h
        sta ,u+
        decb
        beq .e
        lda #'/'
        sta ,u+
        bra .l
.e:     lda #8
        ldx #FBUF
        lbra makstr

; A (0-99) -> two digits at U
bin2d:  ldb #'0'-1
.t:     incb
        suba #10
        bhs .t
        adda #10+'0'
        stb ,u+
        sta ,u+
        rts

; LOF(n) / EOF(n)
f_lof:  lbsr parnum
        lbsr filelof
        lbra givu
f_eof:  lbsr parnum
        lbsr fileof
        lbra truth

; ---------------------------------------------------------------- DEF FN, USR
        org auto
; FN name [(argument)]
fncall: lbsr chrget
        lbsr getnam
        lda VALTYP
        pshs a                  ; the result's type
        ora #80h
        sta VALTYP
        lbsr vfind
        lbcs uferr
        ldx ,x                  ; the definition: "(" or "="
        pshs x
        lda ,x
        cmpa #'('
        bne .noarg
        ldb #'('
        lbsr synchr
        lbsr frmevl
        ldb #')'
        lbsr synchr
        ldd TP
        ldx ,s
        std ,s                  ; the caller's TP for the definition's
        leax 1,x
        stx TP
        lbsr pushf
        lbsr ptrget             ; the parameter
        stx FORPNT
        lda VALTYP
        sta LETTYP
        lbsr popf1
        leas -13,s              ; its value saved: link, address, type, value
        ldd FNLINK
        std ,s
        stx 2,s
        lda VALTYP
        sta 4,s
        leau 5,s
        ldb #8
.sv:    lda ,x+
        sta ,u+
        decb
        bne .sv
        sts FNLINK
        lbsr letv
        ldb #')'
        lbsr synchr
        ldb #TK_EQ
        lbsr synchr
        lbsr frmevl
        lda FAC1T
        cmpa #3
        bne .rs
        lbsr tmpown
.rs:    ldx 2,s                 ; the parameter back
        lda 4,s
        lbsr vsize
        leau 5,s
.rb:    lda ,u+
        sta ,x+
        decb
        bne .rb
        ldd ,s
        std FNLINK
        leas 13,s
        bra .end
.noarg: ldd TP
        std ,s
        stx TP
        ldb #TK_EQ
        lbsr synchr
        lbsr frmevl
.end:   puls d
        std TP
        puls a
        cmpa #3
        beq .s
        lbsr chknum
        lbra fcvt
.s:     lbra chkstr

        org auto
; USRn(x): the routine at USR0-USR9 with FAC1 = x and X = FAC1 (an integer at
; 2,X), or X = the descriptor of a string x (length, address: ZAMA ADVENTURE's
; words); the result in FAC1
usrfn:  clrb
        lbsr chrget
        bcc .p
        cmpa #TK_CON
        beq .c
        suba #'0'
        tfr a,b
        lbsr chrget
        bra .p
.c:     lbsr usrnum
.p:     pshs b
        lbsr parn
        puls b
        lslb
        ldx #USRAD
        ldx b,x
        pshs x
        ldx #FAC1
        lbra usrgo
        org 09CB9h              ; (in a gap: the other routines stay where the system
usrgo:  lda FAC1T               ; disks made before call them)
        cmpa #3
        bne .g
        ldx FAC1+2
.g:     rts                     ; to the routine, which returns to USR's caller

; The rest of SCROUT (in a gap as well), control code A: the cursor's moves right and
; left count in COLPOS, past the line's ends as the sub system goes, as programs
; draw at POS(0) and step it with PRINT CHR$(28); (ZAMA ADVENTURE's instructions).
; Where BS stops, and the orders with bytes after them, only the sub system knows
        org 0A3FAh
ctlpos: cmpa #1Dh
        beq .lt
        cmpa #1Ch
        beq .rt
        cmpa #0Bh
        beq .z
        sta COLASK
        cmpa #08h
        bne .r
        tst COLPOS
        beq .r
.lt:    lda COLPOS
        bne .d
        lda WIDTH
.d:     deca
        bra .s
.rt:    lda COLPOS
        inca
        cmpa WIDTH
        blo .s
.z:     clra
.s:     sta COLPOS
.r:     puls cc,d,x,pc
; POS: COLPOS, as the sub system has it (GBADR) if it may be wrong
poscol: tst COLASK
        beq .k
        clr COLASK
        lda #0Ah
        sta SUBBUF+2
        ldb #3
        lbsr subcmd
        lda SUBBUF+3
        sta COLPOS
.k:     ldb COLPOS
        clra
        lbra givd

        org auto
; The number after USR as a number in the text: B (0-9), TP after it
usrnum: ldx TP
        lbsr conint
        lbcs snerr
        cmpd #9
        lbhi fcerr
        stx TP
        lbra chrgot
