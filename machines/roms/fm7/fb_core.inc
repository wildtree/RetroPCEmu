; F-BASIC: start, command level, program text, statement loop, errors
; (included by fbasic30.asm).
;
; The program text (from TXTTAB): each line is the address of the next (2), its
; number (2), the tokens and characters, and 0; a link of 0 ends it and VARTAB
; points after that. Numbers are kept as their characters. Then the simple
; variables (VARTAB-ARYTAB) and the arrays (ARYTAB-ARYEND). The CPU stack grows
; down from TOPSTK (= STRBOT) and holds the FOR / GOSUB / WHILE frames between
; statements; the strings are allocated downward from MEMTOP to STRBOT.

STRDEF  equ 300             ; string space after a cold start

; ---------------------------------------------------------------- cold / hot start
        org auto
; A = 0: ROM mode. Else the disk BASIC (in RAM) starts it: X = its routine that
; joins in (DSKVEC, the tables at DSKSTN.., DEFDEV, MAXFN, MAXDRV, TXTTAB after
; its buffers, MEMTOP / USRTOP below it), called once the screen is set and before the memory is laid
; out.
cold:   orcc #50h
        lds #0FC7Fh
        tfr x,y
        tfr a,b
        clra
        tfr a,dp
        ldx #0011h              ; the work area
.cl:    clr ,x+
        cmpx #TEXT
        blo .cl
        pshs b,y
        lbsr setvec
        lda #02h
        sta DEFDEV
        lda #0Dh
        sta LPCR
        ldd #0FFFFh
        std UNLIST
        std CURLIN
        ldd #7FFFh
        std MEMTOP
        std USRTOP
        ldd #TEXT
        std TXTTAB
        lda #16
        sta MAXFN
        lda #3
        sta MAXDRV
        lda #03h
        sta CONCTL
        ldd #12345
        std RNDSEED
        std RNDSEED+2
        lbsr scrini
        lbsr rtcget             ; the time and date from the clock, if any
        ldx #pfrom              ; the PF keys (the disk BASIC sets its own)
        lbsr pfset
        puls b,y
        tstb
        beq .rom
        jsr ,y                  ; the disk BASIC joins in
        ldx #6F00h              ; its start code goes (the EXAS compiler looks at
.z:     clr ,x+                 ; 6FFFh before it has written it)
        cmpx MEMTOP
        bls .z
.rom:   ldd #STRDEF
        lbsr setstr
        lbsr newprg
        ldx #msgbnr-1
        lbsr strout1
        ldd DSKVEC
        beq .nd
        ldx #msgdsk-1
        lbsr strout1
.nd:    lbsr crdo
        ldx #msgcpr-1
        lbsr strout1
        ldd TOPSTK              ; the bytes free
        subd VARTAB
        subd #100h
        lbsr outdec
        ldx #msgfre-1
        lbsr strout1
        tst AUTORN              ; a program to run (the disk BASIC's AUTOUTY)
        lbeq ready
        andcc #0EFh             ; (the IRQ on, as at the command level)
        lbsr outfl              ; the message out before the disk is read
        ldx #LBUF               ; RUN "0:name" as if it were typed
        ldd #'R'*256+'U'
        std ,x++
        ldd #'N'*256+'"'
        std ,x++
        ldd #'0'*256+':'
        std ,x++
        ldu #AUTORN
        ldb #8
.an:    lda ,u+
        cmpa #' '
        bls .ae
        sta ,x+
        decb
        bne .an
.ae:    ldd #'"'*256            ; (the block's size as it was: the others stay put)
        std ,x
        lds TOPSTK
        sts STKSAV
        decb
        sex
        std CURLIN              ; FFFFh
        ldx #TEMPST
        stx TEMPPT
        clr INPDEV
        ldx #LBUF
        lbra dirlin
        org auto
msgbnr: fcc "Fake-BASIC Version 3.0"
        fcb 0
msgdsk: fcc " (Disk)"
        fcb 0
msgcpr: fcc "Copyright (c) 2026 WILDTREE/CLAUDE"
        fcb 0Dh, 0
msgfre: fcc " Bytes Free"
        fcb 0Dh, 0Dh, 0

; hot start: the program stays. Carry set: the sub system was reset too
hot:    orcc #50h
        lds #0FC7Fh
        pshs cc
        lbsr setvec
        clr OUTCNT
        clr AUTOF
        puls cc
        bcc .k
        lbsr scrini
        bra .s
.k:     lbsr scrset             ; the console as BASIC has it, its text kept
        lda #1                  ; (the cursor may be anywhere: a new line first)
        sta COLPOS
        lda CONCTL
        lbsr cnsctl
.s:     lbsr vcclr              ; (the stack may have run into it)
        lbra ready

        org auto
; The interrupt vectors through the RAM jumps, the BIOS jump, the hooks
setvec: ldx #0FFF2h             ; SWI3 SWI2 FIRQ IRQ SWI NMI
        ldd #VSWI3
        std ,x++
        ldd #VSWI2
        std ,x++
        ldd #VFIRQ
        std ,x++
        ldd #VIRQ
        std ,x++
        ldd #VSWI
        std ,x++
        ldd #VNMI
        std ,x++
        lda #3Bh                ; RTI
        sta VSWI3
        sta VSWI2
        sta VSWI
        sta VNMI
        lda #7Eh                ; JMP
        sta VIRQ
        sta VFIRQ
        sta BIOSJ
        ldd #0D2FCh
        std VIRQ+1
        ldd #0C953h
        std VFIRQ+1
        ldd #0F17Dh
        std BIOSJ+1
        ldx #chrram             ; CHRGET, around TP
        ldu #CHRGET
        ldb #12
.g:     lda ,x+
        sta ,u+
        decb
        bne .g
        ldx #022Dh              ; the hooks: RTS
        lda #39h
.h:     sta ,x+
        cmpx #02A2h
        blo .h
        lda #7Eh                ; the timer and key IRQ hooks: JMP ED72h, an RTS
        sta HTIMER              ; (a program changes only the address)
        sta HKEY
        ldd #hkrts
        std HTIMER+1
        std HKEY+1
        ldd #fcerr
        std EXECAD
        ldx #USRAD
.u:     std ,x++
        cmpx #USRAD+20
        blo .u
        clr CASIN               ; no IRQ
        clr CASOSH
        clr CASOUT
        rts

; F-BASIC's CHRGET: the next character (D8h: the one at TP), its class as chrget
chrram: fcb 0Ch, 0DAh           ; INC <TP+1
        fcb 26h, 02h            ; BNE
        fcb 0Ch, 0D9h           ; INC <TP
        fcb 0B6h, 0, 0          ; LDA TP's address
        jmp chrgt1

; ---------------------------------------------------------------- command level
        org auto
; "Ready" and the command level
ready:  clr RSTK
        ldx TOPSTK                ; (the program's frames stay for CONT)
        ldd OLDTXT
        beq .s
        ldx OLDSTK
.s:     tfr x,s
        ldd #0FFFFh
        std CURLIN
        clr INERR
        clr BRKFLG
        lbsr motrof
        lbsr fdrop0             ; (an aborted LOAD / SAVE)
        lbsr crdo2
        ldx #msgrdy-1
        lbsr strout1
mainlp: andcc #0EFh              ; BASIC runs with the IRQ on (FD02h masks its
        ldx TOPSTK                ; causes): a program it runs that turns on the
        ldd OLDTXT                ; timer gets it (FIRQ: BREAK is polled)
        beq .s
        ldx OLDSTK
.s:     tfr x,s
        sts STKSAV
        ldd #0FFFFh
        std CURLIN
        ldx #TEMPST
        stx TEMPPT
        clr INPDEV
        tst AUTOF
        beq .in
        ldd AUTOLN              ; AUTO: the number first
        lbsr outdec
        lda #' '
        lbsr scrout
.in:    clrb                    ; no prompt
        lbsr getln
        tsta
        beq .ok
        clr AUTOF               ; CTRL-C / BREAK / CLS
        cmpa #2
        beq mainlp
        lda #0Dh
        lbsr scrout
        bra mainlp
.ok:    lbsr getdrop
        ldx #LBUF               ; trailing spaces off
.e:     tst ,x+
        bne .e
        leax -1,x
.t:     cmpx #LBUF
        beq .te
        lda ,-x
        cmpa #' '
        beq .t
        leax 1,x
.te:    clr ,x
        ldx #LBUF
.sp:    lda ,x
        cmpa #' '
        bne .ns
        leax 1,x
        bra .sp
.ns:    tsta
        beq mainlp
        lbsr isdigit
        bcs .direct
        lbsr linum              ; a program line
        std TMP3
.sp2:   lda ,x                  ; the spaces after the number are not kept
        cmpa #' '
        bne .tx
        leax 1,x
        bra .sp2
.tx:    tst AUTOF
        beq .tk
        tst ,x                  ; AUTO: just the number changes nothing
        beq .adv
.tk:    ldu #KBUF
        lbsr crunch
        ldd TMP3
        lbsr inslin
.adv:   tst AUTOF
        lbeq mainlp
        ldd TMP3
        addd AUTOST
        bcs .aoff
        std AUTOLN
        lbra mainlp
.aoff:  clr AUTOF
        lbra mainlp
.direct:
dirlin: ldu #KBUF               ; (the line at X run)
        lbsr crunch
        ldx #KBUF
        stx TP
        lbra exec
        org auto
msgrdy: fcc "Ready"
        fcb 0Dh, 0

; The decimal number at X -> D (0-65529), X after it; Syntax Error if bigger
linum:  clra
        clrb
.l:     pshs d
        ldb ,x
        subb #'0'
        blo .end
        cmpb #9
        bhi .end
        leax 1,x
        stb TMP5
        puls d
        lslb                    ; D * 10 + the digit
        rola
        bcs .big
        pshs d
        lslb
        rola
        bcs .big
        lslb
        rola
        bcs .big
        addd ,s++
        bcs .big
        addb TMP5
        adca #0
        bcs .big
        cmpd #65529
        bhi .big
        bra .l
.end:   puls d,pc
.big:   lbra snerr

; ---------------------------------------------------------------- tokenizer
        org auto
; The line at X -> tokens at U (0 at the end). U after the 0. A number is FEh, its
; type and its value as in memory (01h a byte and 02h a word for an integer, 04h
; single, 08h double); a line number after GOTO, GOSUB, THEN, ELSE, RESTORE, RESUME
; and RUN (and the list of ON ... GO) is FEh F2h and the number. ELSE is kept as
; ":" ELSE. &H, &O, DATA, REM and strings stay as they are typed.
crunch: clr LISTQ               ; bit 0: in DATA, 1: line numbers, 2/3: GO now/last
.lp:    lda ,x
        lbeq .end
        cmpa #'"'
        lbeq .str
        ldb LISTQ
        bitb #01h
        lbne .data
        cmpa #' '
        lbeq .cp
        cmpa #','               ; a list of line numbers goes on after a comma
        beq .lk
        bitb #02h
        beq .ls1
        lbsr isdigit
        bcc .lk
.ls1:   andb #04h               ; anything else ends it; GO is remembered once
        lslb
        pshs b
        ldb LISTQ
        andb #0F1h
        orb ,s+
        stb LISTQ
.lk:    cmpa #'?'
        bne .n1
        ldb -1,u                ; LOAD? keeps it
        cmpb #TK_LOAD
        lbeq .cp
        lda #TK_PRINT
        leax 1,x
        lbra .tok
.n1:    cmpa #27h
        bne .n2
        lda #TK_REM2
        leax 1,x
        lbra .tok
.n2:    cmpa #'&'
        lbeq .amp
        cmpa #'.'
        bne .n3
        ldb 1,x
        cmpb #'0'
        lblo .cp
        cmpb #'9'
        lbhi .cp
        lbra .num
.n3:    lbsr isdigit
        lbcc .num
        lbsr upcase
        lbsr isalpha
        lbcc .word
        ldy #.ops               ; + - * / ^ > = < and the yen sign
        ldb #TK_PLUS
.o:     tst ,y
        lbeq .cp
        cmpa ,y+
        beq .op
        incb
        cmpb #TK_AND
        bne .o2
        ldb #TK_IDIV
.o2:    bra .o
.op:    tfr b,a
        leax 1,x
        lbra .tok
.ops:   fcc "+-*/^"
        fcb 5Ch
        fcc ">=<"
        fcb 0
        ; a word: the abbreviations, the statements, the functions, else a name
.word:  ldy #abbrev
.ab:    tst ,y
        beq .kw
        pshs x
.abc:   lda ,x+
        lbsr upcase
        ldb ,y+
        bmi .abl
        pshs b
        cmpa ,s+
        beq .abc
.abn:   tst ,y+                 ; to the next entry
        bpl .abn
        lda ,y+
        cmpa #87h
        bne .abn2
        leay 1,y
.abn2:  puls x
        bra .ab
.abl:   andb #7Fh
        pshs b
        cmpa ,s+
        bne .abn3
        leas 2,s                ; matched
        lda ,y+
        sta ,u+
        lbsr .mark
        cmpa #87h
        bne .lp2
        lda ,y
        sta ,u+
        lbsr .mark
.lp2:   lbra .lp
.abn3:  lda ,y+
        cmpa #87h
        bne .abn4
        leay 1,y
.abn4:  puls x
        bra .ab
.kw:    ldy #stwords
        lda #80h
        lbsr .find
        bcc .tok
        ldy #fnwords
        lda #80h
        lbsr .find
        bcc .fnt
        tst DSKSTN              ; DISK mode: the disk BASIC's words too
        beq .name
        ldy DSKSTW
        lda #TK_DSK1
        lbsr .find
        bcc .tok
        ldy DSKFNW
        lda #FN_DSK1
        lbsr .find
        bcs .name
.fnt:   ldb #TK_FUNC
        stb ,u+
        sta ,u+
        lbra .lp
.name:  lda ,x                  ; letters and digits
        lbsr upcase
        lbsr isalpha
        bcc .nc
        lbsr isdigit
        lbcs .lp
.nc:    sta ,u+
        leax 1,x
        bra .name
.tok:   cmpa #TK_ELSE           ; ":" ELSE
        bne .tk1
        ldb -1,u
        cmpb #':'
        beq .tk1
        ldb #':'
        stb ,u+
.tk1:   sta ,u+
        lbsr .mark
        cmpa #TK_REM
        beq .rest
        cmpa #TK_REM2
        beq .rest
        cmpa #TK_DATA
        lbne .lp
        ldb LISTQ
        orb #01h
        stb LISTQ
        lbra .lp
.rest:  lda ,x+                 ; REM: the rest as it is
        sta ,u+
        bne .rest
        rts
.data:  cmpa #':'
        bne .cp
        clr LISTQ
.cp:    sta ,u+
        leax 1,x
        lbra .lp
.str:   sta ,u+                 ; a string: to the closing quote
        leax 1,x
.s:     lda ,x
        beq .end
        sta ,u+
        leax 1,x
        cmpa #'"'
        bne .s
        lbra .lp
.end:   clr ,u+
        rts
.amp:   sta ,u+                 ; &H.. / &O.. / &..
        leax 1,x
        lda ,x
        lbsr upcase
        cmpa #'H'
        beq .a1
        cmpa #'O'
        bne .a2
.a1:    sta ,u+
        leax 1,x
.a2:    lda ,x
        lbsr upcase
        lbsr isdigit
        bcc .a3
        cmpa #'A'
        lblo .lp
        cmpa #'F'
        lbhi .lp
.a3:    sta ,u+
        leax 1,x
        bra .a2
        ; a number: as fin reads it, in its type; a line number: F2h
.num:   ldb LISTQ
        bitb #02h
        beq .nv
        lbsr isdigit
        bcs .nv
        lbsr linum
        pshs d
        ldd #0FEF2h
        std ,u++
        puls d
        std ,u++
        lbra .lp
.nv:    ldd TP
        pshs d,u
        stx TP
        lbsr fin
        ldx TP
        puls d,u
        std TP
        lda #TK_CON
        sta ,u+
        lda FAC1T
        cmpa #2
        bne .nr
        ldd FAC1+2
        tsta
        bne .nw
        lda #1
        sta ,u+
        stb ,u+
        bra .np
.nw:    pshs d
        lda #2
        sta ,u+
        puls d
        std ,u++
.np:    lda -1,x                ; a "%" typed stays after it
        cmpa #'%'
        lbne .lp
        sta ,u+
        lbra .lp
.nr:    sta ,u+
        pshs x
        tfr u,x
        lbsr movmf
        puls x
        ldb FAC1T
        leau b,u
        lbra .lp

; Token A was put: GO, and the words a line number follows (TO / SUB after GO).
; Everything kept.
.mark:  pshs d
        ldb LISTQ
        cmpa #TK_GO
        bne .m1
        orb #04h
        bra .ms
.m1:    cmpa #TK_TO
        beq .m2
        cmpa #TK_SUB
        bne .m3
.m2:    bitb #0Ch
        beq .mr
        bra .on
.m3:    cmpa #TK_THEN
        beq .on
        cmpa #TK_ELSE
        beq .on
        cmpa #8Ah               ; RESTORE
        beq .on
        cmpa #9Ch               ; RESUME
        beq .on
        cmpa #88h               ; RUN
        bne .mr
.on:    orb #02h
.ms:    stb LISTQ
.mr:    puls d,pc

; Look the word at X up in the table at Y (A = its first token): carry clear and
; A = the token, X after the word; carry set if none matches.
.find:  tst ,y
        beq .nf
        pshs x
.fc:    ldb ,x+
        exg a,b
        lbsr upcase
        exg a,b
        pshs b
        ldb ,y+
        bmi .fl
        cmpb ,s+
        beq .fc
.fn:    tst ,y+
        bpl .fn
.fn2:   puls x
        inca
        bra .find
.fl:    andb #7Fh
        cmpb ,s+
        bne .fn2
        leas 2,s
        andcc #0FEh
        rts
.nf:    orcc #01h
        rts

; ---------------------------------------------------------------- program text
        org auto
; Find line D (8F1Eh): carry set and X = the line, or carry clear and X = the
; first line after it (or the end).
fndlin: std TMP1
        ldx TXTTAB
.l:     ldd ,x
        beq .no
        ldd 2,x
        cmpd TMP1
        beq .yes
        bhi .no
        ldx ,x
        bra .l
.yes:   orcc #01h
        rts
.no:    andcc #0FEh
        rts

; The link pointers from TXTTAB (C730h); VARTAB after the end
relink: pshs d,x,u
        lbsr vcclr
        ldx TXTTAB
.l:     ldd ,x
        beq .end
        leau 4,x
        bsr lnend
        stu ,x
        tfr u,x
        bra .l
.end:   leax 2,x
        stx VARTAB
        puls d,x,u,pc

; U in a line's text: U after its 0 (strings, REM, DATA and the numbers are
; stepped over: they may hold any byte). D lost.
lnend:  lda ,u+
        beq .r
        cmpa #'"'
        beq .q
        cmpa #TK_REM
        beq .rm
        cmpa #TK_REM2
        beq .rm
        cmpa #TK_DATA
        beq .dt
        cmpa #TK_FUNC
        beq .f
        cmpa #TK_CON
        bne lnend
        ldb ,u+
        andb #0Fh
        leau b,u
        bra lnend
.f:     leau 1,u
        bra lnend
.q:     lda ,u+
        beq .r
        cmpa #'"'
        bne .q
        bra lnend
.rm:    tst ,u+
        bne .rm
.r:     rts
.dt:    lda ,u+                 ; DATA: to ":" or the end
        beq .r
        cmpa #':'
        beq lnend
        cmpa #'"'
        bne .dt
.dq:    lda ,u+
        beq .r
        cmpa #'"'
        bne .dq
        bra .dt

; X at a number's type (after its FEh): X after the number. Everything else kept.
conskp: pshs b
        ldb ,x+
        andb #0Fh
        abx
        puls b,pc

; X at a number (its FEh): D = its value if it is an integer or a line number
; (carry clear), carry set if it is not; X after it
conint: ldb 1,x
        cmpb #1
        beq .b
        cmpb #2
        beq .w
        cmpb #0F2h
        beq .w
        leax 1,x
        bsr conskp
        orcc #01h
        rts
.b:     ldb 2,x
        clra
        leax 3,x
        andcc #0FEh
        rts
.w:     ldd 2,x
        leax 4,x
        andcc #0FEh
        rts

        org auto
; Move D bytes from X to U (either way), a word at a time. D, X, U lost.
bmove:  pshs y
        std TMP4
        beq .r
        tfr d,y
        pshs x
        cmpu ,s++
        bhi .up
        lsrb                    ; an odd count: a byte first
        bcc .dn
        lda ,x+
        sta ,u+
        leay -1,y
        beq .r
.dn:    ldd ,x++
        std ,u++
        leay -2,y
        bne .dn
.r:     puls y,pc
.up:    leax d,x                ; from the top
        leau d,u
        lsrb
        bcc .u
        lda ,-x
        sta ,-u
        leay -1,y
        beq .r
.u:     ldd ,--x
        std ,--u
        leay -2,y
        bne .u
        puls y,pc

; Put line D (the tokens at KBUF) in the program, or delete it if there are none;
; the variables are cleared (inslnx: they are not, and the stack stays)
inslin: bsr inslnx
        lbra clrvar
inslnx: std TMP3
        lbsr fndlin
        bcc .new
        pshs x                  ; delete the old one
        ldd VARTAB
        subd ,x
        ldu ,s
        ldx ,x
        lbsr bmove
        puls x
        lbsr relink
.new:   tst KBUF
        beq .done
        ldu #KBUF               ; the size: 4 + the tokens and the 0
        lbsr lnend
        tfr u,d
        subd #KBUF-4
        std TMP2
        addd VARTAB
        lbsr chkmem
        pshs x
        ldd VARTAB              ; open the gap
        subd ,s
        ldu ,s
        ldx ,s
        pshs d
        ldd TMP2
        leau d,u
        puls d
        lbsr bmove
        puls u
        stu ,u                  ; a link that is not 0
        ldd TMP3
        std 2,u
        leau 4,u
        ldd TMP2
        addd #KBUF-4
        std TMP4
        ldx #KBUF
.c:     lda ,x+
        sta ,u+
        cmpx TMP4
        blo .c
.done:  lbra relink

; Out of Memory unless D (an address the variables or arrays reach) leaves room
; for the stack: STKBUF bytes, as F-BASIC's 6809 relatives keep (58). All
; registers kept.
STKBUF  equ 64
chkmem: pshs d
        addd #STKBUF
        bcs .om
        pshs d
        tfr s,d
        cmpd ,s++
        bls .om
        puls d,pc
.om:    lbra omerr

; ---------------------------------------------------------------- clearing
        org auto
; NEW (8F39h; 8F38h closes the files too)
newent: tsta
        beq newprg
        lbsr fclose
newprg: ldx TXTTAB
        clr -1,x
        clr ,x
        clr 1,x
        leax 2,x
        stx VARTAB
        clr AUTOF
        clr TRACE
        clr PROTECT
        ldd #0FFFFh
        std UNLIST
; The variables, arrays and strings cleared, the DATA pointer and the stack reset
; (8F4Bh: the pointers for RUN). The return address is kept.
runptr:
clrvar: puls y
        lbsr trapof
        lbsr vcclr
        ldd VARTAB
        std ARYTAB
        std ARYEND
        ldd MEMTOP
        std FRETOP
        ldx #TEMPST
        stx TEMPPT
        ldx #DEFTBL
        lda #4
.d:     sta ,x+
        cmpx #DEFTBL+26
        blo .d
        clra
        clrb
        std ONERR
        std OLDTXT
        std DATLIN
        sta INERR
        ldd TXTTAB
        subd #1
        std DATPTR
        lds TOPSTK
        jmp ,y

; The string space: D bytes below MEMTOP (Out of Memory if the program does not
; leave room). The stack is reset; the return address is kept.
setstr: puls y
        pshs d
        ldd MEMTOP
        subd ,s++
        bcs .om
        addd #1
        pshs d
        ldd VARTAB
        addd #200h
        cmpd ,s
        puls d
        bhi .om
        std STRBOT
        std TOPSTK
        ldd MEMTOP
        std FRETOP
        lds TOPSTK
        jmp ,y
.om:    lbra omerr

; ---------------------------------------------------------------- the statement loop
        org auto
; After a statement: ":" (the next), ELSE or ' (run as statements), 0 (the next
; line), anything else is a Syntax Error. BREAK and the screen output are looked
; at here.
nxtstt: lbsr brkst
        bita #01h               ; (the read took an ATTENTION away)
        beq .a
        tst ATTNP
        beq .b
.a:     lbsr attnh
.b:     bita #02h
        lbeq brk
        tst TRAPF
        lbne trapck
nxtst2: tst OUTCNT
        beq .o
        lbsr outfl
.o:     lbsr chrgot
        cmpa #':'
        lbeq nxtcol
        cmpa #TK_ELSE
        beq exec
        cmpa #TK_REM2
        beq exec
        tsta
        lbne snerr
        ldd CURLIN              ; the end of a line
        cmpd #0FFFFh
        beq dirend
        ldx TP
        ldd 1,x
        lbeq endprg
        leax 1,x
golin:  ldd 2,x                 ; run line X from its start
        std CURLIN
        leax 4,x
        stx TP
        tst TRACE
        beq exec
        lda #'['
        lbsr scrout
        ldd CURLIN
        lbsr outdec
        lda #']'
        lbsr scrout
        bra exec
dirend: tst RSTK
        lbeq ready
        lds RSTK                ; machine code called the statement: back to it
        clr RSTK
        puls d
        std CURLIN
        rts
nxtcol: ldx TP
        leax 1,x
        stx TP
; Run the statement at TP
exec:   sts STKSAV
        ldx TP
        stx STMADR
        jsr HSTMT
        lbsr chrgot
        tsta
        bmi .tok
        lbeq nxtstt
        cmpa #':'
        lbeq nxtstt
        lbsr isalpha
        lbcc let
        lbra snerr
.tok:   cmpa #TK_FUNC
        beq .fn
        cmpa #TK_LAST
        lbhi snerr
        cmpa #TK_DSK1
        blo .rt
        cmpa #TK_DSK9
        bls .dsk
.rt:    suba #80h
        tfr a,b
        clra
        lslb
        rola
        ldx #sttab
        ldx d,x
.go:    pshs x
        lbra chrget             ; to the statement with the next character
.fn:    ldx TP                  ; the functions that are statements too
        ldb 1,x
        stb TMP5
        leax 1,x
        stx TP
        ldx #.fst
.f:     lda ,x+
        lbeq snerr
        cmpa TMP5
        beq .ff
        leax 2,x
        bra .f
.ff:    ldx ,x
        bra .go
.dsk:   ldb DSKSTN              ; the disk BASIC's (Syntax Error in ROM mode)
        lbeq snerr
        suba #TK_DSK1
        lsla
        ldx DSKSTJ
        ldx a,x
        bra .go
.fst:   fcb FN_INPUT
        fdb input
        fcb FN_MID
        fdb midst
        fcb FN_TIME
        fdb timest
        fcb FN_DATE
        fdb datest
        fcb FN_SCREEN
        fdb s_screen
        fcb FN_PEN
        fdb s_pen
        fcb 0

; The end of the program
endprg: tst INERR
        beq .e
        ldb #19                 ; NO Resume
        lbra error
.e:     ldx TP
        stx OLDTXT
        ldd CURLIN
        std OLDLIN
        sts OLDSTK
        lbsr fdrop0
        lbra ready

        org auto
; BREAK while a program runs (8FE1h): "Break in n" with the carry set, only
; "Ready" with it clear (the analysis manual's 3-4); CONT goes on either way
brk:    lda FIRQST
        bita #02h
        beq brk
        orcc #01h
brkent: sts OLDSTK
        ldx TP
        stx OLDTXT
        ldd CURLIN
        std OLDLIN
        lbcc ready
        lbsr crdo2
        ldx #msgbrk-1
        lbsr strout1
        lbsr inline
        lbra ready
msgbrk: fcc "Break"
        fcb 0

; FD04h as A, bit 1 (BREAK) clear also when it was pressed and let go while FIRQ
; was on (a program's handler that goes on to C953h: BRKFLG)
brkst:  lda FIRQST
        tst BRKFLG
        beq .r
        clr BRKFLG
        anda #0FDh
.r:     rts

; " in n" when a program runs, then a new line
inline: ldd CURLIN
        cmpd #0FFFFh
        beq .r
        std DOTLN
        ldx #msgin-1
        lbsr strout1
        ldd CURLIN
        lbsr outdec
.r:     lbra crdo
msgin:  fcc " in "
        fcb 0

        org auto
; The number at TP that conint did not take (one above 32767 typed after LIST,
; DELETE, EDIT, RENUM or AUTO is a single there): a whole single or double
; 0-65529 -> D, X after it (carry clear); carry set if it is not one
lnreal: ldx TP
        ldb 1,x
        cmpb #4
        beq .r
        cmpb #8
        bne .no
.r:     tst 3,x                 ; (none is negative; a minus is a token)
        bmi .no
        addb #1                 ; no fraction below the top 16 bits
.fz:    tst b,x
        bne .no
        decb
        cmpb #5
        bhs .fz
        ldb #90h                ; the top 16 bits shifted down by 90h - the exponent
        subb 2,x
        bcs .no                 ; 65536 on
        cmpb #16
        bhs .no                 ; below 1
        pshs b
        lda 3,x
        ora #80h
        ldb 4,x
.sh:    tst ,s
        beq .sd
        lsra
        rorb
        bcs .nf                 ; nor in the bits shifted out
        dec ,s
        bra .sh
.nf:    leas 1,s
        bra .no
.sd:    leas 1,s
        cmpd #65529
        bhi .no
        leax 1,x
        lbsr conskp             ; (D kept)
        andcc #0FEh
        rts
.no:    orcc #01h
        rts

; ---------------------------------------------------------------- text scanning
        org auto
; TP + 1, then chrgot
chrget: inc TP+1
        bne chrgot
        inc TP
; A = the character at TP after the spaces (TP moves to it). Z set at the end of
; a statement (0, ":", ELSE, '), carry set for a digit or a number (FEh). X kept.
chrgot: lda [TP]
chrgt1: cmpa #' '
        beq .sp
.cls:   cmpa #'0'
        blo .lo
        cmpa #':'               ; 0-9: carry set, Z clear; ":": Z set
        bls .z
        tsta
        bpl .nd                 ; a letter or a sign
        cmpa #TK_ELSE
        beq .z
        cmpa #TK_REM2
        beq .z
        cmpa #TK_CON
        bne .nd
        andcc #0FBh             ; a number: carry set, Z clear
        orcc #01h
        rts
.lo:    cmpa #0                 ; the end of the line: Z set
        rts
.nd:    andcc #0FAh
.z:     rts
.sp:    pshs x                  ; past the spaces
        ldx TP
.s:     leax 1,x
        lda ,x
        cmpa #' '
        beq .s
        stx TP
        puls x
        bra .cls

; The character at TP must be B (Syntax Error), then chrget
synchr: pshs b
        bsr chrgot
        cmpa ,s+
        lbne snerr
        bra chrget

; Z set if the statement ends at TP
chkend: lbsr chrgot
        rts

; After a statement: nothing more may follow (Syntax Error)
endchk: lbsr chrgot
        lbne snerr
        rts

; The line number at TP -> D, TP after it ("." is the last line listed or with an
; error). Carry set if there is none.
linget: lbsr chrgot
        cmpa #'.'
        bne .n
        lbsr chrget
        ldd DOTLN
        andcc #0FEh
        rts
.n:     ldx TP
        cmpa #TK_CON
        bne .a
        lbsr conint
        bcc .got
        lbsr lnreal             ; above 32767 a single or double
        bcs .no
        bra .got
.a:     lbsr isdigit
        bcs .no
        lbsr linum
.got:   stx TP
        pshs d
        lbsr chrgot
        puls d
        andcc #0FEh
        rts
.no:    orcc #01h
        rts

; Carry clear if A is a letter (94FDh)
isalpha:
        cmpa #'A'
        blo .no
        cmpa #'Z'
        bhi .no
        andcc #0FEh
        rts
.no:    orcc #01h
        rts

; Carry clear if A is a digit (9506h)
isdigit:
        cmpa #'0'
        blo .no
        cmpa #'9'
        bhi .no
        andcc #0FEh
        rts
.no:    orcc #01h
        rts

; a-z -> A-Z (C495h)
upcase: cmpa #'a'
        blo .r
        cmpa #'z'
        bhi .r
        suba #20h
.r:     rts

        org auto
; Skip to the end of the statement (":" or 0, not in quotes): DATA, ELSE...
datskp: ldx TP
.l:     lda ,x
        beq .e
        cmpa #':'
        beq .e
        leax 1,x
        cmpa #TK_FUNC
        bne .c
        leax 1,x
        bra .l
.c:     cmpa #TK_CON
        bne .q
        lbsr conskp
        bra .l
.q:     cmpa #'"'
        bne .l
.s:     lda ,x
        beq .e
        leax 1,x
        cmpa #'"'
        bne .s
        bra .l
.e:     stx TP
        rts

        org auto
; Skip to the end of the line
remskp: ldx TP
.l:     tst ,x+
        bne .l
        leax -1,x
        stx TP
        rts

; ---------------------------------------------------------------- output
        org auto
; Print X up to a 0
strout0:
        pshs a
.l:     lda ,x+
        beq .r
        lbsr outchr
        bra .l
.r:     puls a,pc

; Print from X+1 up to a 0 (9BDBh)
strout1:
        leax 1,x
        bra strout0

; Print B characters from X (9C16h)
strout2:
        tstb
        beq .r
.l:     lda ,x+
        lbsr outchr
        decb
        bne .l
.r:     rts

; New line (9B50h)
crdo:   pshs a
        lda #0Dh
        lbsr outchr
        puls a,pc

; New line unless at the start of one (9B47h)
crdo2:  tst COLPOS
        bne crdo
        rts

; D in hex (AC37h), A in hex (AC3Dh)
hexd:   pshs b
        bsr hexa
        puls a
hexa:   pshs a
        lsra
        lsra
        lsra
        lsra
        bsr .d
        puls a
        anda #0Fh
.d:     adda #'0'
        cmpa #'9'
        bls .o
        adda #7
.o:     lbra outchr

; A character to the device of the I/O going on (D0BEh)
outchr: tst INPDEV
        lbne fputc
        lbra scrout

; A character from the device of the I/O going on (D072h)
inchr:  tst INPDEV
        lbne fgetc
        lbra keyin

; MON: the machine code monitor (fb_mach.inc)
monitor:
        lbra mon

; ---------------------------------------------------------------- errors
        org auto
nferr:  ldb #1
        bra error
snerr:  ldb #2
        bra error
rgerr:  ldb #3
        bra error
oderr:  ldb #4
        bra error
fcerr:  ldb #5
        bra error
overfl: ldb #6
        bra error
omerr:  ldb #7
        bra error
ulerr:  ldb #8
        bra error
bserr:  ldb #9
        bra error
dderr:  ldb #10
        bra error
iderr:  ldb #12
        bra error
tmerr:  ldb #13
        bra error
oserr:  ldb #14
        bra error
lserr:  ldb #15
        bra error
sterr:  ldb #16
        bra error
cnerr:  ldb #17
        bra error
uferr:  ldb #18
        bra error
moerr:  ldb #22
        bra error
fnerr:  ldb #23
        bra error
wherr:  ldb #24
        bra error
wnerr:  ldb #25
        bra error
ioerr:  ldb #53
        bra error

; Error B (8DD1h): to the ON ERROR GOTO line, or the message and the command level
error:  stb ERRNUM
        lds STKSAV
        lbsr motrof
        ldx #TEMPST
        stx TEMPPT
        clr INPDEV
        lbsr fdrop0             ; LOAD / SAVE's file goes
        ldd CURLIN
        std ERRLIN
        ldd STMADR
        std ERRTXT
        ldd ONERR
        beq .msg
        tst INERR
        bne .msg
        ldd CURLIN
        cmpd #0FFFFh
        beq .msg
        lda #0FFh
        sta INERR
        ldx ONERR
        lbra golin
.msg:   lds TOPSTK
        clr AUTOF
        clr INERR
        clra
        clrb
        std OLDTXT
        lbsr crdo2
        ldb ERRNUM
        bsr errmsg
        lbsr inline
        lbra ready

; Print error B's message
errmsg: cmpb #26
        bls .lo
        cmpb #50
        blo .unp
        cmpb #73
        bhi .unp
        subb #50-27
        bra .lo
.unp:   ldb #21
.lo:    ldx #errtab
        decb
.f:     beq .p
.s:     tst ,x+
        bne .s
        decb
        bra .f
.p:     leax -1,x
        lbra strout1

; The messages are at F-BASIC's own addresses (the EXAS compiler prints some of them)
        org 0A447h
errtab: fcc "Next Without For",0
        fcc "Syntax Error",0
        fcc "Return Without Gosub",0
        fcc "Out of Data",0
        fcc "Illegal Function Call",0
        fcc "Overflow",0
        fcc "Out of Memory",0
        fcc "Undefined Line Number",0
        fcc "Subscript Out of Range",0
        fcc "Duplicate Definition",0
        fcc "Division By Zero",0
        fcc "Illegal Direct",0
        fcc "Type Mismatch",0
        fcc "Out of String Space",0
        fcc "String Too Long",0
        fcc "String Formula Too Complex",0
        fcc "Can't Continue",0
        fcc "Undefined User Function",0
        fcc "NO Resume",0
        fcc "Resume Without Error",0
        fcc "Unprintable Error",0
        fcc "Missing Operand",0
        fcc "For Without Next",0
        fcc "While Without Wend",0
        fcc "Wend Without While",0
        fcc "Bubble Full",0
        fcc "Bad File Number",0
        fcc "Bad File Mode",0
        fcc "File Already Open",0
        fcc "Device I/O Error",0
        fcc "Input Past End",0
        fcc "Bad File Descriptor",0
        fcc "Direct Statement In File",0
        fcc "File Not Open",0
        fcc "Bad Data In File",0
        fcc "Device In Use",0
        fcc "Device Unavailable",0
        fcc "Buffer Overflow",0
        fcc "Protected Program",0
        fcc "File Not Found",0
        fcc "File Already Exists",0
        fcc "Directory Full",0
        fcc "Too Many Open Disk Files",0
        fcc "Disk Full",0
        fcc "Field Overflow",0
        fcc "String Not Fielded",0
        fcc "Bad Record Number",0
        fcc "Bad File Structure",0
        fcc "Drive Not Ready",0
        fcc "Disk Write Protected",0

; ---------------------------------------------------------------- LIST
        org auto
; Print line X: its number, a space, the words
listln: ldd 2,x
        pshs x
        lbsr outdec
        lda #' '
        lbsr outchr
        puls x
listxt: leax 4,x                ; (the words alone)
        clr LISTQ               ; bit 0 quotes, bit 1 REM, bit 2 DATA
.l:     lda ,x+
        lbeq .end
        ldb LISTQ
        bitb #02h
        lbne .out
        cmpa #'"'
        bne .nq
        eorb #01h
        stb LISTQ
        bra .out
.nq:    bitb #01h
        bne .out
        bitb #04h
        beq .t
        cmpa #':'
        bne .out
        clr LISTQ
        bra .out
.t:     cmpa #':'               ; the ":" of ":" ELSE is not shown
        bne .t1
        ldb ,x
        cmpb #TK_ELSE
        beq .l
.t1:    tsta
        bpl .out
        cmpa #TK_CON
        lbeq .con
        cmpa #TK_FUNC
        beq .fn
        cmpa #TK_REM
        beq .rem
        cmpa #TK_REM2
        beq .rem
        cmpa #TK_DATA
        bne .w
        ldb #04h
        stb LISTQ
        bra .w
.rem:   ldb #02h
        stb LISTQ
.w:     ldy #stwords
        tst DSKSTN
        beq .wp
        cmpa #TK_DSK1
        blo .wp
        cmpa #TK_DSK9
        bhi .wp
        ldy DSKSTW              ; the disk BASIC's word
        suba #TK_DSK1-80h
.wp:    lbsr pword
        bra .l
.fn:    lda ,x+
        beq .end
        ldy #fnwords
        tst DSKSTN
        beq .wp
        cmpa #FN_DSK1
        blo .wp
        cmpa #FN_DSK9
        bhi .wp
        ldy DSKFNW
        suba #FN_DSK1-80h
        bra .wp
.out:   lbsr outchr
        lbra .l
.end:   lbra crdo
        ; a number: an integer or a line number as it is; a real as PRINT shows
        ; it, with "!" or "#" when it would be read back as another type
.con:   ldb ,x                  ; the type
        cmpb #4
        beq .cr
        cmpb #8
        beq .cr
        leax -1,x
        lbsr conint
        lbcs .l
        pshs x
        lbsr outdec
        puls x
        lbra .l
.cr:    stb FAC1T
        leax 1,x
        pshs x
        lbsr movfm
        ldb FAC1T
        lda FAC1
        pshs d                  ; its exponent and type
        lbsr fout
        lda ,x
        cmpa #' '
        bne .c1
        leax 1,x
.c1:    clrb                    ; the digits; bit 6: ".", bit 7: anything else
.c2:    lda ,x+
        beq .c4
        lbsr outchr
        cmpa #'.'
        beq .cd
        cmpa #'0'
        blo .c3
        cmpa #'9'
        bhi .c3
        incb
        bra .c2
.cd:    orb #40h
        bra .c2
.c3:    orb #80h
        bra .c2
.c4:    tstb
        bmi .c6
        lda 1,s
        cmpa #8
        bne .c5
        andb #3Fh
        cmpb #7                 ; double: 8 digits read back as one
        bhi .c6
        lda #'#'
        bra .c7
.c5:    bitb #40h               ; single: with a "." it is read back as one
        bne .c6
        lda ,s                  ; below 32768 it is read back as an integer
        cmpa #90h
        bhs .c6
        lda #'!'
.c7:    lbsr outchr
.c6:    puls d
        puls x
        abx
        lbra .l

        org auto
; The words of line X (C16Fh; the original takes its address from 00A2h, where
; EXAS-FM's compiler puts it, and has it in X too) as text at LBUF, a 0 at the end.
linexp: ldd #LBUF
        std EDCNT
        lda #0FEh
        sta INPDEV
        lbsr listxt
        clr INPDEV
        ldx EDCNT
        clr -1,x                ; (over the line's 0Dh)
        rts

        org auto
; Print the word for token A (80h-) from the table at Y
pword:  pshs x
        suba #80h
.f:     tsta
        beq .p
.s:     tst ,y+
        bpl .s
        deca
        bra .f
.p:     lda ,y+
        pshs a
        anda #7Fh
        lbsr outchr
        puls a
        tsta
        bpl .p
        puls x,pc
