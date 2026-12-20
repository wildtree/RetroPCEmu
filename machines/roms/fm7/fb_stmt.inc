; F-BASIC: the statements (included by fbasic30.asm).
;
; A statement's routine is entered by a jump with TP at the character after its
; token (A = it, Z set at the end of the statement) and the stack as it was
; between statements; it ends by jumping to nxtstt. The FOR, GOSUB and WHILE
; frames are kept on the stack:
;   GOSUB  87h, the line (2), the text pointer after GOSUB n (2)
;   FOR    81h, the variable (2), its type, the limit (8), the step (8), the text
;          pointer after the FOR statement (2), the line (2)
;   WHILE  BEh, the line (2), the WHILE statement (2)

OLDSTK  equ 028h            ; the stack at STOP / BREAK / END (for CONT)
FORSZ   equ 24
SWPARY  equ 02Ah            ; SWAP: ARYTAB before the second variable

        org auto
sttab:  fdb s_end, s_for, s_next, s_data, s_dim, s_read, let, s_go           ; 80
        fdb s_run, s_if, s_rest, s_ret, s_rem, s_rem, s_stop, s_else        ; 88
        fdb s_tron, s_troff, s_swap, s_dstr, s_dint, s_dsng, s_ddbl, s_on   ; 90
        fdb lpopen, s_renum, s_edit, s_error, s_resume, s_auto, s_del, lpopen ; 98
        fdb s_width, s_rem, monitor, s_locate, s_cls, s_console, s_pset, s_preset ; A0
        fdb s_motor, s_skipf, s_save, s_load, s_merge, s_exec, s_open, s_close ; A8
        fdb s_files, s_com, s_key, s_paint, s_beep, s_color, s_line, s_def  ; B0
        fdb s_poke, s_print, s_cont, s_list, s_clear, s_rndm, s_while, s_wend ; B8
        fdb s_new, s_get, s_put, s_circle, s_connect, s_symbol, fcerr, fcerr ; C0
        fdb fcerr, fcerr, s_kill, s_intv                                   ; C8
        fdb snerr, snerr, snerr, snerr, snerr, snerr, snerr, snerr          ; CC
        fdb snerr, snerr, snerr, snerr, snerr, snerr, snerr, snerr          ; D4
        fdb snerr, snerr, snerr, snerr, snerr, snerr, snerr, snerr          ; DC
        fdb snerr, snerr, snerr, snerr                                      ; E4
        fdb snerr, snerr, snerr, snerr, snerr, snerr                        ; E8
        fdb s_chain, s_erase, lpopen, lpopen, s_sound, s_play               ; EE

; ---------------------------------------------------------------- simple ones
        org auto
s_rem:  lbsr remskp
        lbra nxtstt
s_data: lbsr datskp
        lbra nxtstt
; ELSE reached after THEN's statements: the rest of the line is skipped. A number
; in it (FEh, type, value) may hold a 0 byte, so the words are stepped over.
s_else: ldx TP
.l:     lda ,x+
        beq .e
        cmpa #'"'
        beq .q
        cmpa #TK_CON
        beq .c
        cmpa #TK_FUNC
        beq .f
        cmpa #TK_REM
        beq .r
        cmpa #TK_REM2
        bne .l
.r:     tst ,x+                 ; a remark: the rest as it is
        bne .r
        bra .e
.c:     lbsr conskp
        bra .l
.f:     leax 1,x
        bra .l
.q:     lda ,x+
        beq .e
        cmpa #'"'
        bne .q
        bra .l
.e:     leax -1,x
        stx TP
        lbra nxtstt
s_tron: lda #1
        sta TRACE
        lbra nxtstt
s_troff:
        clr TRACE
        lbra nxtstt
s_new:  lda #1
        lbsr newent
        lbra ready
s_end:  lbsr endchk
        ldx TP
        stx OLDTXT
        ldd CURLIN
        std OLDLIN
        sts OLDSTK
        lbsr fclose
        lbra ready
s_stop: lbsr endchk
        sts OLDSTK
        orcc #01h               ; "Break"
        lbra brkent
s_cont: ldx OLDTXT
        lbeq cnerr
        ldd CURLIN              ; only from the command level
        cmpd #0FFFFh
        lbne cnerr
        stx TP
        ldd OLDLIN
        std CURLIN
        lds OLDSTK
        lbra nxtstt

; LET variable = expression
let:    lbsr ptrget
        stx FORPNT
        lda VALTYP
        sta LETTYP
        ldb #TK_EQ
        lbsr synchr
        lbsr frmevl
        lbsr letv
        lbra nxtstt

; POKE address, byte
s_poke: lbsr frmadr
        pshs d
        ldb #','
        lbsr synchr
        lbsr frmbyt
        puls x
        stb ,x
        lbra nxtstt

        org auto
; EXEC [address]: JSR there (DP = 0)
s_exec: beq .def
        lbsr frmadr
        std EXECAD
.def:   jsr [EXECAD]
        clra
        tfr a,dp
        lbra nxtstt

; ERROR n
s_error:
        lbsr frmbyt
        tstb
        lbeq fcerr
        lbra error

; RANDOMIZE [n]: n beyond an integer (RANDOMIZE TIME, up to 86399) seeds from its
; mantissa
s_rndm: beq .t
        lbsr frmnum
        lda FAC1T
        cmpa #2
        beq .i
        lda FAC1
        cmpa #90h               ; |n| < 32768
        blo .i
        ldd FAC1+1
        eorb FAC1+3
        bra .s
.i:     lbsr frcint
.s:     std RNDSEED
        std RNDSEED+2
        lbra nxtstt
.t:     ldd RNDSEED             ; no number: a new seed from the clock
        addd FIRQST-1
        std RNDSEED+2
        lbra nxtstt

; DEFSTR / DEFINT / DEFSNG / DEFDBL letter[-letter], ...
s_dstr: ldb #3
        bra deftyp
s_dint: ldb #2
        bra deftyp
s_dsng: ldb #4
        bra deftyp
s_ddbl: ldb #8
deftyp: stb TMP5
.l:     lbsr chrgot
        lbsr isalpha
        lbcs snerr
        sta TMP5+1
        sta CNT1
        lbsr chrget
        cmpa #TK_MINUS
        bne .set
        lbsr chrget
        lbsr isalpha
        lbcs snerr
        cmpa TMP5+1
        lblo snerr
        sta CNT1
        lbsr chrget
.set:   ldx #DEFTBL-'A'
        ldb TMP5+1
        abx
        lda TMP5
.s:     sta ,x+
        inc TMP5+1
        ldb TMP5+1
        cmpb CNT1
        bls .s
        lbsr chrgot
        cmpa #','
        lbne nxtstt
        lbsr chrget
        bra .l

        org auto
; CLEAR [string space] [, top + 1] (no string space: the one there is)
; CLEAR called by machine code (C77Bh), which then has its stack below the strings
clrrom: puls x
        bra clearx
s_clear:
        ldx #nxtstt
clearx: stx RETAD
        lbsr chrgot
        beq .def
        cmpa #','
        bne .n
        ldd MEMTOP
        addd #1
        subd STRBOT
        std TMP3
        bra .c
.n:     lbsr frmadr
        std TMP3
        lbsr chrgot
        cmpa #','
        bne .s
.c:     lbsr chrget
        lbsr frmadr
        subd #1
        cmpd USRTOP             ; (below the disk BASIC in DISK mode)
        lbhi fcerr
        pshs d                  ; room after the program, before MEMTOP changes
        subd VARTAB
        bcs .om
        cmpd #200h
.om:    puls d
        lblo omerr
        std MEMTOP
.s:     lbsr clrvar
        ldd TMP3
        lbsr setstr
        jmp [RETAD]
.def:   lbsr clrvar
        jmp [RETAD]

; SWAP a, b (the same type)
s_swap: ldd TP
        std SAVEPT
.again: ldd ARYTAB
        std SWPARY
        lbsr ptrget
        stx FORPNT
        lda VALTYP
        sta LETTYP
        ldb #','
        lbsr synchr
        lbsr ptrget
        ldd ARYTAB              ; b was made: a may have moved
        cmpd SWPARY
        beq .ok
        ldd SAVEPT
        std TP
        bra .again
.ok:    lda VALTYP
        cmpa LETTYP
        lbne tmerr
        lbsr vsize
        ldu FORPNT
.c:     lda ,x
        pshs a
        lda ,u
        sta ,x+
        puls a
        sta ,u+
        decb
        bne .c
        lbra nxtstt

; ---------------------------------------------------------------- jumps
        org auto
; GOTO / GOSUB
s_go:   cmpa #TK_TO
        beq .to
        cmpa #TK_SUB
        lbne snerr
        lbsr chrget
        lbsr linget
        lbcs snerr
        lbsr fndlin
        lbcc ulerr
        pshs x
        tfr s,d                 ; room for the frame
        subd #20
        subd ARYEND
        lbcs omerr
        puls x
        ldd TP                  ; the frame
        pshs d
        ldd CURLIN
        pshs d
        lda #TK_GO
        pshs a
        lbra golin
.to:    lbsr chrget
gotoln: lbsr linget
        lbcs snerr
        lbsr fndlin
        lbcc ulerr
; To line X, looking at BREAK and the interrupts first (a loop of GOTOs never
; passes nxtstt)
golck:  ldd CURLIN
        cmpd #0FFFFh
        lbeq golin
        lbsr brkst
        bita #01h
        beq .a
        tst ATTNP
        beq .b
.a:     lbsr attnh
.b:     leax -1,x               ; (the end of the line before: on from there)
        bita #02h
        bne .t
        stx TP
        lbra brk
.t:     tst TRAPF
        bne .tr
        leax 1,x
        lbra golin
.tr:    stx TP
        lbra trapck

        org auto
; RETURN [line]
s_ret:  tfr s,x
.f:     cmpx TOPSTK
        lbhs rgerr
        lda ,x
        cmpa #TK_GO
        beq .got
        cmpa #0E0h
        bhs .trp
        ldb #FORSZ
        cmpa #TK_FOR
        beq .n
        ldb #5
.n:     abx
        bra .f
.trp:   pshs x                  ; an interrupt's routine ends: it may come again
        suba #0E0h
        ldb #5
        mul
        addd #TRAPS
        tfr d,u
        lda 1,u
        anda #01h
        sta 1,u
        lda #1
        sta TRAPF
        puls x
.got:   ldu 3,x                 ; the text after GOSUB n, its line
        ldy 1,x
        leas 5,x
        lbsr chrgot
        lbne gotoln             ; RETURN line
        sty CURLIN
        stu TP
        lbra nxtstt

; RUN [line]
s_run:  beq .start
        cmpa #'"'
        lbeq runfile
        lbsr linget
        lbcs snerr
        std TMP3                ; (clrvar resets the stack)
        lbsr fclose
        lbsr clrvar
        ldd TMP3
        lbsr fndlin
        lbcc ulerr
        lbra golin
.start: lbsr fclose
        lbsr clrvar
runprg: ldx TXTTAB
        ldd ,x
        lbeq ready
        lbra golin

        org auto
; IF expression THEN ... [ELSE ...]  /  IF expression GOTO ...
s_if:   lbsr frmevl
        lda FAC1T
        cmpa #3
        bne .n
        lbsr frestr             ; a string: true if it is not empty
        tfr a,b
        bra .t
.n:     lbsr fsign
.t:     pshs b
        lbsr chrgot
        cmpa #TK_THEN
        beq .then
        cmpa #TK_GO
        lbne snerr
        puls b
        tstb
        beq .false
        lbra exec
.then:  puls b
        tstb
        beq .false
        lbsr chrget
        lbcs gotoln
        lbra exec
.false: clr CNT1                ; to the ELSE of this IF
        ldx TP
.l:     lda ,x+
        beq .eol
        cmpa #'"'
        beq .q
        cmpa #TK_FUNC
        beq .ff
        cmpa #TK_REM
        beq .eol2
        cmpa #TK_REM2
        beq .eol2
        cmpa #TK_IF
        beq .if
        cmpa #TK_CON
        beq .fe
        cmpa #TK_ELSE
        bne .l
        tst CNT1
        beq .else
        dec CNT1
        bra .l
.if:    inc CNT1
        bra .l
.fe:    lbsr conskp
        bra .l
.ff:    leax 1,x
        bra .l
.q:     lda ,x+
        beq .eol
        cmpa #'"'
        bne .q
        bra .l
.eol2:  tst ,x+
        bne .eol2
.eol:   leax -1,x
        stx TP
        lbra nxtstt
.else:  stx TP
        lbsr chrgot
        lbcs gotoln
        lbra exec

        org auto
; ON ERROR GOTO n / ON n GOTO / GOSUB line, ...
s_on:   cmpa #TK_ERROR
        bne .n
        lbsr chrget
        ldb #TK_GO
        lbsr synchr
        ldb #TK_TO
        lbsr synchr
        lbsr linget
        lbcs snerr
        cmpd #0
        bne .set
        std ONERR
        tst INERR               ; in the handler: the error stops the program
        lbeq nxtstt
        clr INERR
        ldb ERRNUM
        lbra error
.set:   lbsr fndlin
        lbcc ulerr
        stx ONERR
        lbra nxtstt
.n:     cmpa #TK_KEY            ; the interrupts
        bne .n1
        lbsr chrget
        ldb #10
        lbsr trapn
        addb #TR_KEY
        lbra trapon
.n1:    cmpa #TK_COM
        bne .n2
        lbsr chrget
        ldb #5
        lbsr trapn
        incb
        lbra trapon
.n2:    ldb #TR_INTV
        cmpa #TK_INTV
        beq .n3
        cmpa #TK_FUNC
        bne .n4
        ldx TP
        lda 1,x
        ldb #TR_TIME
        cmpa #FN_TIME
        beq .n5
        clrb
        cmpa #FN_PEN
        bne .n4
.n5:    lbsr chrget
.n3:    lbsr chrget
        lbra trapon
.n4:    lbsr frmbyt
        stb CNT1
        lbsr chrgot
        cmpa #TK_GO
        lbne snerr
        lbsr chrget
        sta CNT2                ; TO or SUB
        cmpa #TK_TO
        beq .sk
        cmpa #TK_SUB
        lbne snerr
.sk:    lbsr chrget
.l:     dec CNT1
        beq .this
        lda CNT1
        cmpa #0FFh              ; 0: none
        beq .none
        lbsr linget
        lbcs snerr
        lbsr chrgot
        cmpa #','
        bne .none
        lbsr chrget
        bra .l
.none:  lbsr datskp
        lbra nxtstt
.this:  lda CNT2
        cmpa #TK_TO
        lbeq gotoln
        lbsr linget             ; GOSUB: the frame returns after the list
        lbcs snerr
        pshs d
        lbsr datskp
        tfr s,d
        subd #20
        subd ARYEND
        lbcs omerr
        puls d
        lbsr fndlin
        lbcc ulerr
        ldd TP
        pshs d
        ldd CURLIN
        pshs d
        lda #TK_GO
        pshs a
        lbra golin

        org auto
; RESUME [0 / NEXT / line]
s_resume:
        tst INERR
        bne .ok
        ldb #20
        lbra error
.ok:    clr INERR
        ldd ERRLIN
        std CURLIN
        ldx ERRTXT
        lbsr chrgot
        beq .same
        cmpa #TK_NEXT
        beq .next
        lbsr linget
        lbcs snerr
        cmpd #0
        beq .same
        lbsr fndlin
        lbcc ulerr
        lbra golin
.same:  stx TP
        lbra exec
.next:  stx TP
        lbsr chrgot             ; skip the statement
        cmpa #TK_FUNC
        beq .d
        tsta
        bpl .d
        lbsr chrget
.d:     lbsr datskp
        lbra nxtstt

; ---------------------------------------------------------------- FOR / NEXT
        org auto
s_for:  lda #1
        sta SUBFLG
        lbsr ptrget
        clr SUBFLG
        lda VALTYP
        cmpa #3
        lbeq tmerr
        stx FORPNT
        sta LETTYP
        tfr s,y                 ; a frame for this variable goes, and those above it
.f:     cmpy TOPSTK
        bhs .nf
        lda ,y
        cmpa #TK_FOR
        bne .nf
        cmpx 1,y
        beq .old
        leay FORSZ,y
        bra .f
.old:   leas FORSZ,y
        sts STKSAV
.nf:    tfr s,d
        subd #FORSZ+40
        subd ARYEND
        lbcs omerr
        ldb #TK_EQ
        lbsr synchr
        lbsr frmnum
        lbsr letv
        ldb #TK_TO
        lbsr synchr
        lbsr frmnum
        lda LETTYP
        lbsr fcvt
        lbsr pushf              ; the limit
        lbsr chrgot
        cmpa #TK_STEP
        bne .one
        lbsr chrget
        lbsr frmnum
        bra .st
.one:   ldd #1
        lbsr givd
.st:    lda LETTYP
        lbsr fcvt
        lbsr endchk
        lbsr popf2              ; FAC2 = the limit
        ldx FORPNT
        lda LETTYP
        leas -FORSZ,s
        ldu CURLIN
        stu 22,s
        ldu TP
        stu 20,s
        sta 3,s
        stx 1,s
        lda #TK_FOR
        sta ,s
        leax 12,s               ; the step
        lbsr movmf
        lbsr f2to1
        leax 4,s                ; the limit
        lbsr movmf
        lbsr forchk             ; past the limit already: to after the NEXT
        lbcc nxtstt
        leas FORSZ,s
        lbra forskp

        org auto
; The FOR frame at S+2: carry set if its variable is past the limit
forchk: ldx 3,s                 ; the variable
        lda 5,s
        sta FAC1T
        sta FAC2T
        lbsr movfm
        leax 6,s
        lbsr movf2
        lda 14,s                ; the step's sign: the top bit of an integer,
        ldb 5,s                 ; of a real's second byte
        cmpb #2
        beq .sg
        lda 15,s
.sg:    sta MN
        lda FAC1T
        cmpa #2
        bne .real
        ldd FAC1+2
        cmpd FAC2+2
        beq .in
        blt .lt
        tst MN                  ; above the limit
        bpl .out
        bra .in
.lt:    tst MN
        bmi .out
        bra .in
.real:  lbsr fcmp               ; sign(var - limit)
        tstb
        beq .in
        bmi .lt
        tst MN
        bpl .out
.in:    andcc #0FEh
        rts
.out:   orcc #01h
        rts

        org auto
; NEXT [variable, ...]
s_next: beq .any
.v:     lda #1
        sta SUBFLG
        lbsr ptrrd
        clr SUBFLG
        bra .fnd
.any:   ldx #0
.fnd:   tfr s,y
.f:     cmpy TOPSTK
        lbhs nferr
        lda ,y
        cmpa #TK_FOR
        lbne nferr
        cmpx #0
        beq .got
        cmpx 1,y
        beq .got
        leay FORSZ,y
        bra .f
.got:   tfr y,s
        ldx 1,s                 ; variable + step
        lda 3,s
        sta FAC1T
        sta FAC2T
        lbsr movfm
        leax 12,s
        lbsr movf2
        lda FAC1T
        cmpa #2
        bne .r
        ldd FAC1+2
        addd FAC2+2
        lbvs overfl
        std FAC1+2
        bra .s
.r:     lbsr fadd
.s:     ldx 1,s
        lbsr movmf
        lbsr forchk
        bcs .done
        ldd 22,s                ; again
        std CURLIN
        ldd 20,s
        std TP
        lbra nxtstt
.done:  leas FORSZ,s
        sts STKSAV
nextc:  lbsr chrgot
        cmpa #','
        lbne nxtstt
        lbsr chrget
        lbra s_next.v

        org auto
; Skip the loop that is not run: to after its NEXT (NEXT a, b counts each)
forskp: clr CNT1
        ldx TP
.l:     lda ,x+
        bne .nz
        ldd ,x                  ; the next line
        lbeq fnerr
        ldd 2,x
        std CURLIN
        leax 4,x
        bra .l
.nz:    cmpa #'"'
        beq .q
        cmpa #TK_FUNC
        beq .ff
        cmpa #TK_REM
        beq .rem
        cmpa #TK_REM2
        beq .rem
        cmpa #TK_DATA
        beq .data
        cmpa #TK_FOR
        beq .for
        cmpa #TK_CON
        beq .fe
        cmpa #TK_NEXT
        bne .l
.nx:    dec CNT1                ; each variable of NEXT closes one
        bmi .this
        stx TP
        lbsr chrgot
        beq .nl
        lbsr datskp1
        ldx TP
        lda ,x
        cmpa #','
        bne .nl2
        leax 1,x
        bra .nx
.nl:    ldx TP
.nl2:   bra .l
.this:  stx TP
        lbsr chrgot             ; after this variable
        lbeq nxtstt
        lbsr datskp1
        lbra nextc
.for:   inc CNT1
        bra .l
.fe:    lbsr conskp
        bra .l
.ff:    leax 1,x
        bra .l
.q:     lda ,x+
        beq .q0
        cmpa #'"'
        bne .q
        bra .l
.q0:    leax -1,x
        bra .l
.rem:   tst ,x+
        bne .rem
        leax -1,x
        lbra .l
.data:  stx TP
        lbsr datskp
        ldx TP
        lbra .l

; Skip one variable name (and its subscripts) at TP
datskp1:
        ldx TP
.l:     lda ,x
        lbsr isalpha
        bcc .s
        lbsr isdigit
        bcc .s
        cmpa #'%'
        beq .s
        cmpa #'!'
        beq .s
        cmpa #'#'
        beq .s
        cmpa #'$'
        bne .e
.s:     leax 1,x
        bra .l
.e:     stx TP
        lbra chrgot

; ---------------------------------------------------------------- WHILE / WEND
        org auto
s_while:
        lbsr frmevl
        lda FAC1T
        cmpa #3
        lbeq tmerr
        clr CNT2                ; 1: its frame is on top (looked at after the
        tfr s,d                 ; condition: comparing strings uses CNT2)
        cmpd TOPSTK
        bhs .ev
        lda ,s
        cmpa #TK_WHILE
        bne .ev
        ldd 3,s
        cmpd STMADR
        bne .ev
        inc CNT2
.ev:    lbsr fsign
        tstb
        beq .false
        tst CNT2
        lbne nxtstt
        tfr s,d
        subd #20
        subd ARYEND
        lbcs omerr
        ldd STMADR
        pshs d
        ldd CURLIN
        pshs d
        lda #TK_WHILE
        pshs a
        lbra nxtstt
.false: tst CNT2
        beq .sk
        leas 5,s
.sk:    clr CNT1                ; to after the WEND that closes it
        ldx TP
.l:     lda ,x+
        bne .nz
        ldd ,x
        lbeq wherr
        ldd 2,x
        std CURLIN
        leax 4,x
        bra .l
.nz:    cmpa #'"'
        beq .q
        cmpa #TK_FUNC
        beq .ff
        cmpa #TK_REM
        beq .rem
        cmpa #TK_REM2
        beq .rem
        cmpa #TK_WHILE
        beq .w
        cmpa #TK_CON
        beq .fe
        cmpa #TK_WEND
        bne .l
        dec CNT1
        bpl .l
        stx TP
        lbra nxtstt
.w:     inc CNT1
        bra .l
.fe:    lbsr conskp
        bra .l
.ff:    leax 1,x
        bra .l
.q:     lda ,x+
        beq .q0
        cmpa #'"'
        bne .q
        bra .l
.q0:    leax -1,x
        bra .l
.rem:   tst ,x+
        bne .rem
        leax -1,x
        bra .l

        org auto
s_wend: tfr s,d
        cmpd TOPSTK
        lbhs wnerr
        lda ,s
        cmpa #TK_WHILE
        lbne wnerr
        ldd 1,s
        std CURLIN
        ldd 3,s
        std TP
        lbra exec

; ---------------------------------------------------------------- PRINT
        org auto
; PRINT [#n,] items: ; , TAB( SPC( USING
s_print:
        clr PSTAT
        cmpa #'@'               ; PRINT@: kanji
        lbeq prkanj
        cmpa #'#'
        bne .l
        lbsr chrget
        lbsr frmbyt
        lbsr fselo
        ldb #','
        lbsr synchr
.l:     lbsr chrgot
        lbeq .end
        cmpa #TK_USING
        lbeq pusing
        cmpa #';'
        bne .c
        lbsr chrget
        lda #1
        sta PSTAT
        bra .l
.c:     cmpa #','
        bne .tab
        lbsr chrget
        lda #1
        sta PSTAT
        lbsr iscas              ; a cassette's items are apart already
        bcs .l
        lda COLPOS              ; the next 14-column zone
.z:     suba #14
        bhs .z
        nega
        tfr a,b
        addb COLPOS
        cmpb WIDTH
        blo .zs
        lbsr crdo
        bra .l
.zs:    tfr a,b
        lbsr spaces
        bra .l
.tab:   cmpa #TK_TAB
        beq .t
        cmpa #TK_SPC
        bne .item
.t:     pshs a
        lbsr chrget
        lbsr frmbyt
        pshs b
        ldb #')'
        lbsr synchr
        puls b
        puls a
        cmpa #TK_SPC
        beq .sp
        subb COLPOS             ; TAB(n): to column n
        bls .t2
.sp:    bsr spaces
.t2:    lda #1
        sta PSTAT
        bra .l
.item:  clr PSTAT
        lbsr frmevl
        lda FAC1T
        cmpa #3
        beq .str
        lbsr fout               ; a number and a space after it
        clrb
.n:     tst b,x
        beq .nl
        incb
        bra .n
.nl:    incb
        tst INPDEV
        bne .np
        addb COLPOS
        bcs .nw
        cmpb WIDTH
        bls .np
.nw:    lbsr crdo2
.np:    ldx #FBUF
        lbsr strout0
        lda #' '
        lbsr outchr
        bra .ie
.str:   lbsr frestr
        tfr a,b
        lbsr strout2
.ie:    lbsr iscas              ; on a cassette a CR after each item
        lbcc .l
        lbsr crdo
        lda #1
        sta PSTAT
        lbra .l
.end:   tst PSTAT
        bne .r
        lbsr crdo
.r:     clr INPDEV
        lbra nxtstt

; Carry set if PRINT # goes to a cassette file. All registers kept.
iscas:  tst INPDEV
        beq .n
        pshs b,x
        lbsr curdev
        puls b,x
        bmi .n
        orcc #01h
        rts
.n:     andcc #0FEh
        rts

; B spaces
spaces: tstb
        beq .r
.l:     lda #' '
        lbsr outchr
        decb
        bne .l
.r:     rts

; PRINT USING format; items
        org auto
pusing: lbsr chrget
        lbsr frmstr
        lbsr frestr             ; the format to LBUF
        sta USINGP
        beq .fc
        ldu #LBUF
.cp:    ldb ,x+
        stb ,u+
        deca
        bne .cp
        clr ,u                  ; (a field ends there, not in what follows)
        ldb #';'
        lbsr synchr
        clr USINGI
        clr CNT2                ; a field was found
.item:  lbsr ufield             ; literals, then the field: B its kind
        pshs b
        lbsr frmevl
        puls b
        lbsr ufmt
        lbsr chrgot
        beq .end
        cmpa #';'
        beq .nx
        cmpa #','
        lbne snerr
.nx:    lbsr chrget
        bne .item
        lda #1                  ; ended by ; or ,
        sta PSTAT
        bra .r
.end:   clr PSTAT
        lbsr ulit               ; the literals up to the next field
        lbsr crdo
.r:     clr INPDEV
        lbra nxtstt
.fc:    lbra fcerr

        org auto
; Print the format's literals up to the next field (from USINGI); wraps once
; past the end. Returns B = the field: 1 "!", 2 "&", 3 "\..\", 4 a number; the
; field's description in WRK.
ufield: lda #2
        sta CNT1
.l:     ldb USINGI
        cmpb USINGP
        blo .c
        clr USINGI
        dec CNT1
        bne .l
        lbra fcerr              ; no field at all
.c:     bsr uscan
        tstb
        bne .r
        ldx #LBUF               ; a literal
        ldb USINGI
        lda b,x
        inc USINGI
        cmpa #'_'
        bne .p
        ldb USINGI
        cmpb USINGP
        bhs .l
        lda b,x
        inc USINGI
.p:     lbsr outchr
        bra .l
.r:     rts

; Print the literals before the next field (after the last item)
ulit:   ldb USINGI
        cmpb USINGP
        bhs .r
        bsr uscan
        tstb
        bne .r
        ldx #LBUF
        ldb USINGI
        lda b,x
        inc USINGI
        cmpa #'_'               ; "_": the next as it is
        bne .p
        ldb USINGI
        cmpb USINGP
        bhs .r
        lda b,x
        inc USINGI
.p:     lbsr outchr
        bra ulit
.r:     rts

; Is there a field at USINGI? B = its kind (0: none). The field is consumed into
; WRK: +0 digits before ".", +1 after, +2 flags (1 "+" in front, 2 "-" after, 4
; "+" after, 8 ",", 10h "**", 20h the yen sign (5Ch 5Ch), 40h "^^^^"), +3 the
; string field's length. The string fields are "!", "&  &" (fixed) and "@".
uscan:  ldx #LBUF
        ldb USINGI
        abx
        lda ,x
        clr WRK
        clr WRK+1
        clr WRK+2
        cmpa #'!'
        bne .amp
        inc USINGI
        ldb #1
        rts
.amp:   cmpa #'@'
        bne .bs
        inc USINGI
        ldb #2
        rts
.bs:    cmpa #'&'
        bne .num
        ldb #1
.b1:    pshs b
        addb USINGI
        cmpb USINGP
        puls b
        bhs .no
        lda b,x
        cmpa #'&'
        beq .bok
        cmpa #' '
        bne .no
        incb
        bra .b1
.bok:   incb
        stb WRK+3
        addb USINGI
        stb USINGI
        ldb #3
        rts
.no:    clrb
        rts
.num:   pshs x                  ; a number: [+] [** / $$] # , . # [^^^^] [+ -]
        clrb
        cmpa #'+'
        bne .n1
        lda 1,x
        cmpa #'#'
        beq .plus
        cmpa #'.'
        lbne .nn
.plus:  lda #1                  ; (a place in the field)
        sta WRK+2
        inc WRK
        leax 1,x
        lda ,x
.n1:    cmpa #'*'
        bne .n2
        lda 1,x
        cmpa #'*'
        lbne .nn
        lda 2,x                 ; "**" and the yen sign
        cmpa #5Ch
        bne .st
        inc WRK
        leax 1,x
        lda #30h
        bra .two
.st:    lda #10h
        bra .two
.n2:    cmpa #5Ch               ; two yen signs
        bne .n3
        lda 1,x
        cmpa #5Ch
        lbne .nn
        lda #20h
.two:   ora WRK+2
        sta WRK+2
        leax 2,x
        lda WRK
        adda #2
        sta WRK
        lda ,x
.n3:    cmpa #'#'
        beq .d
        cmpa #'.'
        bne .chk
        lda 1,x
        cmpa #'#'
        bne .chk
        bra .d
.dl:    leax 1,x
        lda ,x
.d:     cmpa #'#'
        bne .d2
        inc WRK
        bra .dl
.d2:    cmpa #','
        bne .d3
        lda WRK+2
        ora #08h
        sta WRK+2
        inc WRK
        bra .dl
.d3:    cmpa #'.'
        bne .ex
.f:     leax 1,x
        lda ,x
        cmpa #'#'
        bne .ex
        inc WRK+1
        bra .f
.ex:    ldd ,x                  ; ^^^^
        cmpd #5E5Eh
        bne .tr
        ldd 2,x
        cmpd #5E5Eh
        bne .tr
        lda WRK+2
        ora #40h
        sta WRK+2
        leax 4,x
.tr:    lda ,x
        cmpa #'-'
        bne .t2
        lda #02h
        bra .t3
.t2:    cmpa #'+'
        bne .end
        lda WRK+2
        bita #01h
        bne .end
        lda #04h
.t3:    ora WRK+2
        sta WRK+2
        leax 1,x
.end:   tfr x,d                 ; the field's end
        subd ,s++
        addb USINGI
        stb USINGI
        ldb #4
        rts
.chk:   lda WRK                 ; "**" / "$$" alone are a field
        bne .ex
.nn:    puls x
        clrb
        rts

        org auto
; Print FAC1 by the field B (WRK)
ufmt:   cmpb #4
        lbeq unum
        stb TMP5
        lbsr chkstr
        lbsr frestr
        ldb TMP5
        cmpb #1
        bne .a
        ldb #1                  ; "!": the first character
        bra .w
.a:     cmpb #2
        bne .b
        tfr a,b                 ; "&": all of it
        lbra strout2
.b:     ldb WRK+3               ; "\  \": that many, padded
.w:     pshs b
        cmpa ,s
        bhs .p
        tfr a,b
.p:     pshs b
        lbsr strout2
        puls b
        lda ,s+
        pshs b
        suba ,s+
        tfr a,b
        lbra spaces

        org auto
; A number by the field in WRK
unum:   lbsr chknum
        lda FAC1T
        sta WRK+5               ; (a double's exponent is D+nn)
        lda #8
        lbsr fcvt
        clr WRK+4
        tst FAC1
        beq .z
        lda FAC1+8
        sta WRK+4
.z:     clr FAC1+8
        lda WRK+2
        bita #40h
        lbne uexp
        clra                    ; * 10^decimals, + 0.5: the digits
        ldb WRK+1
        lbsr fscale
        ldx #CHALF
        lbsr faddx
        lbsr fton
        lbsr r2dec              ; DIGBUF, B = how many
        lda WRK+1               ; at least decimals + 1 of them
        inca
        pshs a
        cmpb ,s+
        bhs .ok
        pshs b                  ; zeros in front
        suba ,s+
        sta CNT2
        ldx #DIGBUF
        abx
        tfr x,u
        pshs a
        lda CNT2
        leau a,u
        puls a
        pshs b
.sh:    tstb
        beq .sz
        lda ,-x
        sta ,-u
        decb
        bra .sh
.sz:    ldx #DIGBUF
        ldb CNT2
.zf:    lda #'0'
        sta ,x+
        decb
        bne .zf
        puls b
        addb CNT2
.ok:    stb CNT1                ; the digits
        tfr b,a
        suba WRK+1
        sta MI                  ; of the integer part
        ldu #FBUF               ; the part before "." at FBUF
        lda WRK+2
        bita #01h
        beq .s1
        lda #'+'
        tst WRK+4
        bpl .s3
        lda #'-'
        bra .s3
.s1:    bita #06h
        bne .s4
        tst WRK+4
        bpl .s4
        lda #'-'
.s3:    sta ,u+
.s4:    lda WRK+2
        bita #20h
        beq .s5
        lda #5Ch
        sta ,u+
.s5:    ldx #DIGBUF
        lda MI                  ; a lone 0 goes when there is no room for it
        cmpa #1
        bne .id
        lda ,x
        cmpa #'0'
        bne .id
        tfr u,d
        subd #FBUF
        cmpb WRK
        blo .id
        leax 1,x
        clr MI
.id:    lda MI
        sta MN
.il:    tst MN
        beq .ie
        lda ,x+
        sta ,u+
        dec MN
        beq .ie
        lda WRK+2
        bita #08h
        beq .il
        lda MN
.c3:    suba #3
        bhi .c3
        bne .il
        lda #','
        sta ,u+
        bra .il
.ie:    stx STRP
        tfr u,d
        subd #FBUF
        stb MJ                  ; its length
        cmpb WRK
        bls .pad
        lda #'%'
        lbsr outchr
        bra .out
.pad:   lda WRK
        suba MJ
        tfr a,b
        lda #' '
        pshs a
        lda WRK+2
        bita #10h
        beq .pd
        lda #'*'
        sta ,s
.pd:    puls a
        tstb
        beq .out
.pl:    lbsr outchr
        decb
        bne .pl
.out:   ldx #FBUF
        ldb MJ
        lbsr strout2
        ldb WRK+1               ; the decimals
        beq .tr
        lda #'.'
        lbsr outchr
        ldx STRP
        lbsr strout2
.tr:
usgnaf: lda WRK+2               ; the sign after
        bita #02h
        beq .t2
        lda #' '
        tst WRK+4
        bpl .to
        lda #'-'
.to:    lbra outchr
.t2:    bita #04h
        beq .r
        lda #'+'
        tst WRK+4
        bpl .to
        lda #'-'
        bra .to
.r:     rts

        org auto
; "^^^^": the field's digits (one place kept for the sign unless it comes after)
; and E+nn (D+nn for a double)
uexp:   lda WRK
        ldb WRK+2
        bitb #06h
        bne .a
        deca
        bpl .a
        clra
.a:     sta WRK+6                  ; before "."
        adda WRK+1
        bne .a2
        inca                    ; (at least one digit)
        inc WRK+6
.a2:    cmpa #16
        bls .a3
        lda #16
.a3:    sta NDIG
        tst FAC1
        bne .nz
        ldx #DIGBUF             ; 0: zeros, the exponent 0
        ldb NDIG
.z:     lda #'0'
        sta ,x+
        decb
        bne .z
        clra
        ldb WRK+6
        std XEXP
        bra .p
.nz:    lbsr fdigs
.p:     lda WRK+2               ; the sign in front
        bita #01h
        beq .s1
        lda #'+'
        tst WRK+4
        bpl .s3
        lda #'-'
        bra .s3
.s1:    bita #06h
        bne .s4
        lda #' '
        tst WRK+4
        bpl .s3
        lda #'-'
.s3:    lbsr outchr
.s4:    ldx #DIGBUF
        ldb WRK+6
        beq .d
.i:     lda ,x+
        lbsr outchr
        decb
        bne .i
.d:     ldb NDIG
        subb WRK+6
        beq .e
        lda #'.'
        lbsr outchr
.f:     lda ,x+
        lbsr outchr
        decb
        bne .f
.e:     lda #'E'
        ldb WRK+5
        cmpb #8
        bne .e1
        lda #'D'
.e1:    lbsr outchr
        clra
        ldb WRK+6
        pshs d
        ldd XEXP
        subd ,s++
        lda #'+'
        tstb
        bpl .e2
        negb
        lda #'-'
.e2:    lbsr outchr
        lda #'0'-1
.e3:    inca
        subb #10
        bcc .e3
        addb #'0'+10
        pshs b
        lbsr outchr
        puls a
        lbsr outchr
        lbra usgnaf

        org auto
; The 7-byte integer at R+1 -> its decimal digits at DIGBUF (no leading zeros,
; "0" for 0), B = how many
r2dec:  ldu #DIGBUF+20
        clr CNT1
.l:     ldx #R+1                ; divide by 10
        clra
        ldb #7
        stb MN
.d:     ldb ,x                  ; A:byte / 10
        lbsr div10
        stb ,x+
        dec MN
        bne .d
        adda #'0'
        sta ,-u
        inc CNT1
        ldx #R+1
        ldb #7
.zt:    tst ,x+
        bne .l
        decb
        bne .zt
        ldx #DIGBUF             ; to the start of DIGBUF
        ldb CNT1
.mv:    lda ,u+
        sta ,x+
        decb
        bne .mv
        ldb CNT1
        rts

; D (A < 10) / 10: B = the quotient, A = the remainder
div10:  pshs x
        ldx #8
.l:     lslb
        rola
        cmpa #10
        blo .n
        suba #10
        incb
.n:     leax -1,x
        bne .l
        puls x,pc

; ---------------------------------------------------------------- INPUT
        org auto
; INPUT ["prompt"{;|,}] variables (TP after FFh A6h) / INPUT #n, variables
input:  cmpa #'#'
        lbeq inpf
        ldx TP
        stx SAVTXT              ; for "Redo from start"
inp0:   lda #1                  ; "? " after the prompt
        sta CNT1
        lbsr inprm
        ldx #LBUF
        lbsr getln
        tsta
        lbne inpbrk
        lbsr getdrop
        ldx #LBUF
        stx SAVEPT
        lda #1
        sta INPFLG
.item:  lbsr ptrget
        stx FORPNT
        lda VALTYP
        sta LETTYP
        ldx SAVEPT
        lbsr getitm
        bcs .redo
        stx SAVEPT
        lbsr letv
        lbsr chrgot
        beq .done
        ldb #','
        lbsr synchr
        ldx SAVEPT              ; the answer must go on
        lda ,x
        cmpa #','
        bne .redo
        leax 1,x
        stx SAVEPT
        bra .item
.done:  ldx SAVEPT
        tst ,x
        beq .ok
        ldx #msgext-1
        lbsr strout1
        lbsr crdo
.ok:    lbra nxtstt
.redo:  ldx #msgrdo-1
        lbsr strout1
        lbsr crdo
        ldx SAVTXT
        stx TP
        lbsr chrgot
        bra inp0
msgrdo: fcc "?Redo from start"
        fcb 0
msgext: fcc "?Extra ignored"
        fcb 0

; BREAK / CTRL-C while INPUT waits: "Break" (no CONT)
inpbrk: clra
        clrb
        std OLDTXT
        lda #0Dh
        lbsr scrout
        ldx #msgbrk-1
        lbsr strout1
        lbsr inline
        lbra ready

        org auto
; The prompt at TP to LBUF, then the SF order (the field typed starts after it):
; B = its length. A string literal and ";" (with "? " when CNT1 is 1) or ","
; (without); no prompt: "? " (CNT1 1).
inprm:  ldu #LBUF
        lbsr chrgot
        cmpa #'"'
        bne .q
        pshs u
        lbsr frmevl
        lbsr frestr
        puls u
        cmpa #100
        bls .c
        lda #100
.c:     tsta
        beq .ce
.cl:    ldb ,x+
        stb ,u+
        deca
        bne .cl
.ce:    lbsr chrgot
        cmpa #','
        beq .nq
        ldb #';'
        lbsr synchr
        bra .q
.nq:    lbsr chrget
        bra .e
.q:     tst CNT1
        beq .e
        ldd #3F20h              ; "? "
        std ,u++
.e:     lda #11h
        sta ,u+
        lda FORECOL
        sta ,u+
        tfr u,d
        subd #LBUF
        rts

; INPUT #n, variables: a field of the file each
inpf:   lbsr chrget
        lbsr frmbyt
        lbsr fseli
        ldb #','
        lbsr synchr
        lda #1
        sta INPFLG
.item:  lbsr ptrget
        stx FORPNT
        lda VALTYP
        sta LETTYP
        lbsr rdfld
        ldx #LBUF
        lbsr getitm
        bcc .ok
        ldb #58                 ; Bad Data In File
        lbra error
.ok:    lbsr letv
        lbsr chrgot
        beq .done
        ldb #','
        lbsr synchr
        bra .item
.done:  clr INPDEV
        lbra nxtstt

        org auto
; LINE INPUT ["prompt";] string variable / LINE INPUT #n, string variable
; (TP after FFh A6h)
lininp: cmpa #'#'
        beq .f
        clr CNT1
        lbsr inprm
        ldx #LBUF
        lbsr getln
        tsta
        lbne inpbrk
        lbsr getdrop
        bra .set
.f:     lbsr chrget
        lbsr frmbyt
        lbsr fseli
        ldb #','
        lbsr synchr
        lbsr rdline
.set:   lbsr ptrget
        stx FORPNT
        lda VALTYP
        sta LETTYP
        cmpa #3
        lbne tmerr
        ldx #LBUF
        clra
.n:     tst a,x
        beq .m
        inca
        cmpa #255
        blo .n
.m:     lbsr makstr
        lbsr letv
        clr INPDEV
        lbra nxtstt

        org auto
; The item at X (an answer to INPUT, a DATA item, a field of a file) for a
; variable of type LETTYP -> FAC1 (a string: a temporary pointing at the item, which
; letv copies unless it is in the program text, as DATA is). X after it, at the
; "," or the end. Carry set if it is not a number when one is needed or something
; else follows it. INPFLG 0 (READ): ":" ends an item too.
getitm: lda ,x
        cmpa #' '
        bne .s0
        leax 1,x
        bra getitm
.s0:    ldb LETTYP
        cmpb #3
        beq .str
        lbsr valnum
        bra .tail
.str:   cmpa #'"'
        bne .raw
        leax 1,x
        tfr x,u
.ql:    lda ,x
        beq .qe
        cmpa #'"'
        beq .qe
        leax 1,x
        bra .ql
.qe:    pshs u
        tfr x,d
        subd ,s
        tst ,x
        beq .q2
        leax 1,x
.q2:    puls u
        pshs x
        tfr b,a
        tfr u,x
        lbsr strtmp
        puls x
.tail:  lda ,x
        cmpa #' '
        bne .term
        leax 1,x
        bra .tail
.term:  lda ,x
        beq .ok
        cmpa #','
        beq .ok
        tst INPFLG
        bne .bad
        cmpa #':'
        beq .ok
.bad:   orcc #01h
        rts
.ok:    andcc #0FEh
        rts
.raw:   tfr x,u                 ; to the "," or the end, trailing spaces off
.rl:    lda ,x
        beq .re
        cmpa #','
        beq .re
        tst INPFLG
        bne .rn
        cmpa #':'
        beq .re
.rn:    leax 1,x
        bra .rl
.re:    pshs x                  ; where it goes on
.rt:    pshs u
        cmpx ,s++
        beq .rz
        lda -1,x
        cmpa #' '
        bne .rz
        leax -1,x
        bra .rt
.rz:    pshs u
        tfr x,d
        subd ,s++
        tfr b,a
        tfr u,x
        lbsr strtmp
        puls x
        andcc #0FEh
        rts

; ---------------------------------------------------------------- READ / RESTORE
        org auto
; READ variables
s_read: clr INPFLG
.item:  lbsr ptrget
        stx FORPNT
        lda VALTYP
        sta LETTYP
        lbsr datnxt
        lbsr getitm
        bcc .ok
        ldd DATLIN              ; a bad item: Syntax Error in the DATA line
        std CURLIN
        lbra snerr
.ok:    stx DATPTR
        lbsr letv
        lbsr chrgot
        lbeq nxtstt
        ldb #','
        lbsr synchr
        bra .item

; The next DATA item: X at it (Out of Data if there is none)
datnxt: ldx DATPTR
        lda ,x
        cmpa #','
        bne .scan
        leax 1,x
        rts
.scan:  lda ,x+                 ; to the next DATA statement
        beq .eol
        cmpa #TK_DATA
        beq .r
        cmpa #'"'
        beq .str
        cmpa #TK_REM
        beq .rem
        cmpa #TK_REM2
        beq .rem
        cmpa #TK_CON
        beq .fe
        cmpa #TK_FUNC
        bne .scan
        leax 1,x
        bra .scan
.fe:    lbsr conskp
        bra .scan
.str:   lda ,x+
        beq .eol
        cmpa #'"'
        bne .str
        bra .scan
.rem:   tst ,x+
        bne .rem
.eol:   ldd ,x                  ; X at the next line's link
        lbeq oderr
        ldd 2,x
        std DATLIN
        leax 4,x
        bra .scan
.r:     rts

; RESTORE [line]
s_rest: beq .top
        lbsr linget
        lbcs snerr
        lbsr fndlin
        lbcc ulerr
        leax -1,x               ; the 0 before the line
        stx DATPTR
        lbra nxtstt
.top:   ldx TXTTAB
        leax -1,x
        stx DATPTR
        lbra nxtstt

; ---------------------------------------------------------------- DIM, ERASE
        org auto
; DIM name(n, ...), ...
s_dim:  lda #1
        sta DIMFLG
        lbsr ptrget
        clr DIMFLG
        lbsr chrgot
        lbeq nxtstt
        ldb #','
        lbsr synchr
        bra s_dim

; ERASE name, ...: the arrays go
s_erase:
        lbsr getnam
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
        ldd ,u                  ; found: U = its end
        leau d,u
        leau 2,u
        pshs x,u                ; (X at ,s, U at 2,s)
        ldd ARYEND              ; the arrays after it move down
        subd 2,s
        ldx 2,s
        ldu ,s
        lbsr bmove
        puls x,u
        pshs x                  ; ARYEND - its size
        tfr u,d
        subd ,s++
        pshs d
        ldd ARYEND
        subd ,s++
        std ARYEND
        bra .nxt
.nx:    ldb 1,x
        leax 2,x
        abx
        ldd ,x++
        leax d,x
        bra .f
.nxt:   lbsr chrgot
        lbeq nxtstt
        ldb #','
        lbsr synchr
        bra s_erase

; ---------------------------------------------------------------- DEF FN, DEF USR
        org auto
; DEF FN name[(parameter)] = expression: the FN variable (type | 80h) keeps the
; address of its "(" or "="
s_def:  cmpa #TK_USR
        beq .usr
        cmpa #TK_FN
        lbne snerr
        ldd CURLIN
        cmpd #0FFFFh
        lbeq iderr
        lbsr chrget
        lbsr getnam
        lda VALTYP
        ora #80h
        sta VALTYP
        lbsr vfind
        bcc .h
        lbsr vnew
.h:     lbsr chrgot
        ldd TP
        std ,x
        lbsr datskp
        lbra nxtstt
.usr:   clrb                    ; DEF USR[n] = address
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
        ldb #TK_EQ
        lbsr synchr
        lbsr frmadr
        tfr d,u
        puls b
        lslb
        ldx #USRAD
        stu b,x
        lbra nxtstt

; ---------------------------------------------------------------- LIST, DELETE
        org auto
; A range of lines at TP: [a][-[b]] -> WRK2 (first), WRK2+2 (last)
lrange: ldd #0
        std WRK2
        ldd #65529
        std WRK2+2
        lbsr chrgot
        beq .r
        cmpa #TK_MINUS
        beq .to
        lbsr linget
        lbcs snerr
        std WRK2
        std WRK2+2
        lbsr chrgot
        cmpa #TK_MINUS
        bne .r
.to:    ldd #65529
        std WRK2+2
        lbsr chrget
        beq .r
        lbsr linget
        lbcs snerr
        std WRK2+2
.r:     rts

; LIST [range] / LIST "file"[, range]: the lines in ascii to a file
s_list: cmpa #'"'
        beq .f
        lbsr isalpha
        bcs .s
.f:     lbsr getfnm
        lbsr chrgot
        beq .f2
        ldb #','
        lbsr synchr
.f2:    lbsr lrange
        lbsr endchk
        clr FTYPE
        clr CURFN
        lda #0FFh
        sta FASCII
        lda #2
        lbsr fopen
        lda #1
        sta INPDEV
        bsr .go
        clr INPDEV
        lbsr fclos1
        lbra ready
.s:     lbsr lrange
        lbsr endchk
        bsr .go
        lbra ready
.go:    ldd WRK2
        lbsr fndlin
.l:     ldd ,x
        beq .e
        ldd 2,x
        cmpd WRK2+2
        bhi .e
        std DOTLN
        lda FIRQST              ; BREAK
        bita #02h
        beq .brk
        pshs x
        lbsr listln
        puls x
        ldx ,x
        bra .l
.brk:   lda FIRQST
        bita #02h
        beq .brk
.e:     rts

        org auto
; DELETE range
s_del:  lbsr lrange
        lbsr endchk
        lbsr dellin
        lbsr clrvar
        lbra ready

        org auto
; The lines from WRK2 to WRK2+2 deleted (Illegal Function Call if there are none)
dellin: bsr delrng
        lbeq fcerr
        rts
; ... Z set if there are none (CHAIN MERGE goes on then)
delrng: ldd WRK2
        lbsr fndlin
        pshs x                  ; the first to go
        ldd WRK2+2
        lbsr fndlin
        bcc .nf
        ldx ,x                  ; after the last
.nf:    cmpx ,s
        bhi .k
        leas 2,s                ; none in the range
        orcc #04h
        rts
.k:     ldd VARTAB
        pshs x
        subd ,s++
        puls u
        lbsr bmove
        lbsr relink
        andcc #0FBh
        rts

; ---------------------------------------------------------------- AUTO, EDIT
        org auto
; AUTO [start][,step]
s_auto: ldd #10
        std AUTOLN
        std AUTOST
        lbsr chrgot
        beq .go
        cmpa #','
        beq .st
        lbsr linget
        lbcs snerr
        std AUTOLN
        lbsr chrgot
        beq .go
.st:    ldb #','
        lbsr synchr
        beq .go
        lbsr linget
        lbcs snerr
        cmpd #0
        lbeq fcerr
        std AUTOST
.go:    lbsr endchk
        lda #1
        sta AUTOF
        lbra mainlp

; EDIT [line]: the line listed and the cursor put at its start
s_edit: lbsr linget
        bcc .n
        ldd DOTLN
.n:     pshs d
        lbsr endchk
        puls d
        lbsr fndlin
        lbcc ulerr
        ldd TMP1
        std DOTLN
        pshs x
        clra                    ; count what it lists as
        clrb
        std EDCNT
        lda #0FFh
        sta INPDEV
        lbsr listln
        clr INPDEV
        puls x
        lbsr crdo2
        lbsr listln
        ldb WIDTH               ; the rows it takes (the 0Dh counted too)
        clra
        std TMP5
        ldd EDCNT
        subd #1
        clr CNT1
.r:     inc CNT1
        subd TMP5
        bhi .r
        lda #1Eh                ; the cursor up
.u:     lbsr scrput
        dec CNT1
        bne .u
        lbra mainlp

; ---------------------------------------------------------------- RENUM
        org auto
; RENUM [new][,[old][,step]]: the lines from old on get new, new + step, ...;
; GOTO, GOSUB, THEN, ELSE, RESTORE, RESUME, RUN and ON ... GO in the text follow.
RNEW    equ WRK2
ROLD    equ WRK2+2
RSTEP   equ WRK2+4
s_renum:
        ldd #10
        std RNEW
        std RSTEP
        clra
        clrb
        std ROLD
        lbsr chrgot
        beq .chk
        cmpa #','
        beq .o
        lbsr linget
        lbcs snerr
        std RNEW
        lbsr chrgot
        beq .chk
.o:     ldb #','
        lbsr synchr
        beq .chk
        cmpa #','
        beq .s
        lbsr linget
        lbcs snerr
        std ROLD
        lbsr chrgot
        beq .chk
.s:     ldb #','
        lbsr synchr
        lbsr linget
        lbcs snerr
        cmpd #0
        lbeq fcerr
        std RSTEP
.chk:   lbsr endchk
        ldd ROLD                ; the line before old must stay below new
        lbsr fndlin
        stx TMP6                ; the first line renumbered
        ldx TXTTAB
        clra
        clrb
.pv:    cmpx TMP6
        beq .pe
        ldd 2,x
        ldx ,x
        bra .pv
.pe:    cmpd RNEW
        bhs .fc
        ldx TMP6                ; the last new number must fit
        ldd RNEW
        std TMP5
.cl:    ldd ,x
        beq .refs
        ldd TMP5
        cmpd #65529
        bhi .fc
        addd RSTEP
        bcs .last
        std TMP5
        ldx ,x
        bra .cl
.last:  ldx ,x                  ; past 65535: only if that was the last line
        ldd ,x
        beq .refs
.fc:    lbra fcerr
        ; the references in the text
.refs:  ldx TXTTAB
.ln:    ldd ,x
        lbeq .nums
        leax 4,x
.sc:    lda ,x+
        beq .ln
        cmpa #'"'
        beq .str
        cmpa #TK_REM
        beq .rem
        cmpa #TK_REM2
        beq .rem
        cmpa #TK_DATA
        beq .dat
        cmpa #TK_FUNC
        beq .fn
        cmpa #TK_CON
        beq .con
        cmpa #TK_TO             ; GO TO, GO SUB: a list (ON ... GO)
        beq .lst
        cmpa #TK_SUB
        beq .lst
        cmpa #TK_THEN
        beq .one
        cmpa #TK_ELSE
        beq .one
        cmpa #8Ah               ; RESTORE
        beq .one
        cmpa #9Ch               ; RESUME
        beq .one
        cmpa #88h               ; RUN
        beq .one
        bra .sc
.fn:    leax 1,x
        bra .sc
.con:   ldb ,x                  ; a line number (F2h) changes in place
        cmpb #0F2h
        beq .ref
        lbsr conskp
        bra .sc
.ref:   leax 1,x
        lbsr rnf2
        bra .sc
.str:   lda ,x+
        beq .ln
        cmpa #'"'
        bne .str
        bra .sc
.rem:   tst ,x+
        bne .rem
        bra .ln
.dat:   lda ,x
        beq .sc
        cmpa #':'
        beq .sc
        cmpa #'"'
        bne .d1
        leax 1,x
        bra .str
.d1:    leax 1,x
        bra .dat
.one:   clr CNT2
        bra .num
.lst:   lda #1
        sta CNT2
.num:   lda ,x                  ; spaces
        cmpa #' '
        bne .n1
        leax 1,x
        bra .num
.n1:    lbsr isdigit
        lbcs .sc
        lbsr rnref              ; the number at X changed, X after it
        tst CNT2
        lbeq .sc
.n2:    lda ,x
        cmpa #' '
        bne .n3
        leax 1,x
        bra .n2
.n3:    cmpa #','
        lbne .sc
        leax 1,x
        bra .num
        ; the lines' own numbers
.nums:  ldx TMP6
        ldd RNEW
.nl:    ldu ,x
        beq .done
        std 2,x
        addd RSTEP
        ldx ,x
        bra .nl
.done:  lbsr relink
        lbsr clrvar
        lbra ready

        org auto
; The line number at X (F2h's two bytes): its new number. X after it.
rnf2:   ldd ,x
        pshs x
        lbsr fndlin             ; not a line, or before old: left alone
        bcc .k
        cmpx TMP6
        blo .k
        stx TMP4
        ldx TMP6
        ldd RNEW
.ix:    cmpx TMP4
        beq .g
        addd RSTEP
        ldx ,x
        bra .ix
.g:     puls x
        std ,x++
        rts
.k:     puls x
        leax 2,x
        rts

; The line number in the text at X: changed to its new number (the text moves
; when its length changes). X after it.
rnref:  pshs x
        lbsr linum              ; D = the old number, X after it
        stx SAVEPT
        std TMP5
        lbsr fndlin             ; carry clear: not a line, left alone
        lbcc .keep
        cmpx TMP6
        blo .keep
        stx TMP4                ; its new number: new + step * (its index)
        ldx TMP6
        ldd RNEW
.ix:    cmpx TMP4
        beq .got
        addd RSTEP
        ldx ,x
        bra .ix
.got:   ldu #FBUF+8             ; its digits
        clr ,-u
.dg:    pshs u
        lbsr divd10             ; D / 10: D, A' = the digit
        puls u
        adda #'0'
        sta ,-u
        ldd TMP2
        bne .dg
        tfr u,y                 ; Y = the new digits
        ldb #0
.ln:    tst b,y
        beq .lc
        incb
        bra .ln
.lc:    stb CNT1                ; new length
        ldd SAVEPT              ; old length
        subd ,s
        stb MN
        cmpb CNT1
        beq .put
        ldb CNT1                ; the difference
        subb MN
        sex
        std TMP3
        addd VARTAB
        lbsr chkmem
        ldd ,s                  ; the rest of the text to start + the new length
        addb CNT1
        adca #0
        tfr d,u
        ldd VARTAB
        subd SAVEPT
        ldx SAVEPT
        pshs y
        lbsr bmove
        puls y
        ldd VARTAB
        addd TMP3
        std VARTAB
        ldx TMP6                ; the first line renumbered may move
        cmpx SAVEPT
        blo .t6
        ldd TMP3
        leax d,x
        stx TMP6
.t6:    lbsr relink
.put:   puls x                  ; the digits
        ldb CNT1
.pc:    lda ,y+
        sta ,x+
        decb
        bne .pc
        rts
.keep:  puls x
        ldx SAVEPT
        rts

        org auto
; D / 10: TMP2 = the quotient, A = the remainder (D lost)
divd10: std TMP2
        ldx #16
        clra
.l:     lsl TMP2+1
        rol TMP2
        rola
        cmpa #10
        blo .n
        suba #10
        inc TMP2+1
.n:     leax -1,x
        bne .l
        rts

; ---------------------------------------------------------------- MID$, TIME$, DATE$
        org auto
; MID$(string variable, start[, length]) = string (TP after FFh 9Eh)
midst:  ldb #'('
        lbsr synchr
        lbsr ptrget
        lda VALTYP
        cmpa #3
        lbne tmerr
        pshs x
        ldd 1,x                 ; not in the string space: a copy first
        cmpd STRBOT
        blo .cp
        cmpd MEMTOP
        bls .in
.cp:    lda ,x
        ldx 1,x
        lbsr makstr
        ldx FAC1+2
        ldu ,s
        lda ,x
        sta ,u
        ldd 1,x
        std 1,u
        lbsr tmpfre
.in:    ldb #','
        lbsr synchr
        lbsr frmbyt
        tstb
        lbeq fcerr
        pshs b
        ldb #255
        lbsr chrgot
        cmpa #','
        bne .nl
        lbsr chrget
        lbsr frmbyt
.nl:    pshs b
        ldb #')'
        lbsr synchr
        ldb #TK_EQ
        lbsr synchr
        lbsr frmstr
        lbsr frestr             ; A = its length, X its characters
        ldu 2,s                 ; the variable
        ldb 1,s                 ; start
        cmpb ,u
        lbhi fcerr
        pshs a                  ; how many: the least of length, the string's,
        lda ,u                  ; and what is left from start
        suba 2,s
        inca
        cmpa ,s
        bls .m1
        lda ,s
.m1:    cmpa 1,s
        bls .m2
        lda 1,s
.m2:    leas 1,s
        sta CNT1
        ldb 1,s                 ; the place
        decb
        clra
        ldu 1,u
        leau d,u
        tst CNT1
        beq .e
.c:     ldb ,x+
        stb ,u+
        dec CNT1
        bne .c
.e:     leas 4,s
        lbra nxtstt

        org auto
; TIME$ = "hh:mm:ss" (SETIME) (TP after FFh A9h)
; TIME$ = "hh:mm:ss" / TIME "hh:mm:ss" (when ON TIME GOSUB comes) / TIME ON |
; OFF | STOP
timest: cmpa #'$'
        beq .set
        cmpa #TK_ON
        beq .c
        cmpa #TK_OFF
        beq .c
        cmpa #TK_STOP
        bne .al
.c:     ldb #TR_TIME
        lbra trapct
.al:    ldu #SUBBUF+9           ; the alarm (T1-I)
        bra .t
.set:   lbsr chrget
        ldb #TK_EQ
        lbsr synchr
        ldu #SUBBUF+5           ; the clock (T1)
.t:     pshs u
        lbsr frmstr
        lbsr frestr
        puls u
        cmpa #8
        lbne fcerr
        ldb #3
.l:     pshs b
        lbsr dec2
        cmpa #60
        lbhs fcerr
        sta ,u+
        puls b
        decb
        beq .e
        lda ,x+
        cmpa #':'
        lbne fcerr
        bra .l
.e:     lda -3,u
        cmpa #24
        lbhs fcerr
        clr ,u                  ; 20 ms
        lda #3Dh
        sta SUBBUF+2
        ldd #0209h              ; T1 only
        cmpu #SUBBUF+9
        blo .s
        lda TCSH                ; the alarm on: TC, T1-I
        ora #01h
        sta TCSH
        sta SUBBUF+4
        ldd #050Dh
.s:     sta SUBBUF+3
        lbsr subcmd
        lda SUBBUF+3            ; (the clock too, if any)
        cmpa #02h
        bne .x
        lbsr rtcpt
.x:     lbra endnx

        org auto
; DATE$ = "yy/mm/dd" (kept at 02FAh, a digit a byte)
datest: ldb #'$'
        lbsr synchr
        ldb #TK_EQ
        lbsr synchr
        lbsr frmstr
        lbsr frestr
        cmpa #8
        lbne fcerr
        ldu #02FAh
        ldb #3
.l:     pshs b
        lda ,x
        suba #'0'
        cmpa #9
        lbhi fcerr
        sta ,u+
        lda 1,x
        suba #'0'
        cmpa #9
        lbhi fcerr
        sta ,u+
        leax 2,x
        puls b
        decb
        beq .e
        lda ,x+
        cmpa #'/'
        lbne fcerr
        bra .l
.e:     lbsr rtcpd              ; (the clock too, if any)
        lbra nxtstt

; Two decimal digits at X -> A (X after them)
dec2:   lda ,x+
        suba #'0'
        cmpa #9
        lbhi fcerr
        ldb #10
        mul
        pshs b
        lda ,x+
        suba #'0'
        cmpa #9
        lbhi fcerr
        adda ,s+
        rts

; ---------------------------------------------------------------- ON ... GOSUB
        org auto
; An interrupt waits (from nxtstt, TP at the end of a statement): the first that
; is on, not stopped and not in its routine is called as by GOSUB, its frame
; marked 0E0h + its number (RETURN lets it come again).
trapck: clr TRAPF
        ldd CURLIN
        cmpd #0FFFFh
        lbeq nxtst2             ; not in direct mode
        ldx #TRAPS
        clrb
.l:     tst 2,x
        beq .n
        tst ,x
        bne .on
        clr 2,x                 ; off: forgotten
        bra .n
.on:    tst 1,x
        bne .n                  ; stopped or in its routine: it waits
        ldu 3,x
        bne .go
.n:     leax 5,x
        incb
        cmpb #NTRAPS
        blo .l
        lbra nxtst2
.go:    clr 2,x
        lda #2
        sta 1,x
        addb #0E0h
        stb TMP5
        tfr s,d
        subd #20
        subd ARYEND
        lbcs omerr
        ldd TP
        pshs d
        ldd CURLIN
        pshs d
        lda TMP5
        pshs a
        tfr u,x
        lbra golin

; The statement must end here
endnx:  lbsr endchk
        lbra nxtstt

; X = interrupt B's entry
trapad: pshs d
        lda #5
        mul
        addd #TRAPS
        tfr d,x
        puls d,pc

; All interrupts off (RUN, NEW, CLEAR)
trapof: pshs d,x
        ldx #TRAPS
        ldb #NTRAPS*5
.c:     clr ,x+
        decb
        bne .c
        clr TRAPF
        ldd PFINT
        beq .r
        clra
        clrb
        std PFINT
        lbsr pfintc
.r:     puls d,x,pc

; The sub system's INTCTL from PFINT
pfintc: pshs d
        ldd PFINT
        std SUBBUF+3
        lda #2Ch
        sta SUBBUF+2
        ldb #5
        lbsr subcmd
        puls d,pc

; "(" n ")" with n from 1 to B -> B = n - 1
trapn:  pshs b
        ldb #'('
        lbsr synchr
        lbsr frmbyt
        tstb
        lbeq fcerr
        cmpb ,s+
        lbhi fcerr
        decb
        pshs b
        ldb #')'
        lbsr synchr
        puls b,pc

        org auto
; ON | OFF | STOP for interrupt B, then the statement ends
trapct: lbsr trapad
        lbsr chrgot
        cmpa #TK_ON
        beq .on
        cmpa #TK_STOP
        beq .st
        cmpa #TK_OFF
        lbne snerr
        clr ,x
        clr 2,x
        clra
        bra .pf
.on:    lda #1
        sta ,x
        sta TRAPF
        lda 1,x
        anda #02h
        sta 1,x
        lda #1
        bra .pf
.st:    lda 1,x
        ora #01h
        sta 1,x
        bra .e
.pf:    subb #TR_KEY            ; a PF key: it interrupts while on or stopped
        bcs .e
        cmpb #10
        bhs .e
        pshs a
        ldx #PFINT+1
        lda #1
.sh:    tstb
        beq .b
        lsla
        bne .s1
        leax -1,x
        lda #1
.s1:    decb
        bra .sh
.b:     tst ,s+
        beq .off
        ora ,x
        bra .w
.off:   coma
        anda ,x
.w:     sta ,x
        lbsr pfintc
.e:     lbsr chrget
        lbra endnx

; ON KEY(n) / COM(n) / TIME / INTERVAL / PEN GOSUB line (from s_on): B = its
; number, TP at GOSUB
trapon: lbsr trapad
        pshs x
        lbsr chrgot
        ldb #TK_GO
        lbsr synchr
        ldb #TK_SUB
        lbsr synchr
        lbsr linget
        lbcs snerr
        cmpd #0
        beq .z
        lbsr fndlin
        lbcc ulerr
        tfr x,d
.z:     puls x
        std 3,x
        lbra endnx

; KEY(n) ON | OFF | STOP / KEY LIST / KEY n, string (from s_key)
keytrp: ldb #10
        lbsr trapn
        addb #TR_KEY
        lbra trapct
        org auto
keylst: lbsr chrget
        lbsr endchk
        bsr keyls1
        lbra nxtstt
; The PF keys' strings on the screen, returning (DB98h)
keyls1: ldb #1
.k:     pshs b
        stb SUBBUF+3
        lda #2Bh                ; GETPF
        sta SUBBUF+2
        ldb #4
        lbsr subcmd
        ldx #SUBBUF+5
        ldb SUBBUF+4
.c:     tstb
        beq .n
        lda ,x+
        cmpa #' '
        blo .s
        lbsr scrout
.s:     decb
        bra .c
.n:     lbsr crdo
        puls b
        incb
        cmpb #10
        bls .k
        lbra outfl

; INTERVAL seconds / INTERVAL ON | OFF | STOP
s_intv: cmpa #TK_ON
        beq .c
        cmpa #TK_OFF
        beq .c
        cmpa #TK_STOP
        beq .c
        lbsr frmnum             ; seconds (up to 65535, the fraction dropped)
        lbsr frcadr
        pshs d
        lda 1,s                 ; in 20 ms: seconds * 50
        ldb #50
        mul
        std SUBBUF+15
        clr SUBBUF+14
        clr SUBBUF+13
        lda ,s
        ldb #50
        mul
        addb SUBBUF+15
        adca #0
        stb SUBBUF+15
        sta SUBBUF+14
        leas 2,s
        ldd SUBBUF+13           ; T2 = T2-D
        std SUBBUF+17
        ldd SUBBUF+15
        std SUBBUF+19
        lda TCSH                ; T2 on, again and again
        ora #02h
        anda #0FBh
        sta TCSH
        sta SUBBUF+4
        ldd #3D19h              ; SETIME: TC, T2, T2-D
        std SUBBUF+2
        ldb #21
        lbsr subcmd
        lbra nxtstt
.c:     ldb #TR_INTV
        lbra trapct

; COM(n) ON | OFF | STOP (no RS-232C here: no interrupts come). COMMON (COM MON)
; is skipped as DATA is: CHAIN reads it. MON must come right after COM: "COM MON"
; is COM's (a Syntax Error).
s_com:  cmpa #TK_MON
        bne .c
        ldx TP
        ldb -1,x
        cmpb #TK_COM
        lbeq s_data
.c:     ldb #5
        lbsr trapn
        incb
        lbra trapct

; PEN ON | OFF | STOP (no light pen here)
s_pen:  clrb
        lbra trapct
