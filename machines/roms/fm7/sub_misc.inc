; FM-7 sub system ROM: keyboard, PF keys, timer, maintenance and CONT (included
; by subsys_c.asm).

        org auto
; ---------------------------------------------------------------- key buffer
; Key B into the buffer (FIRQ). Unbuffered mode keeps only the latest key.
keyput: tst KEYMD
        bne keypush
        lda KEYW
        sta KEYR
keypush:
        pshs a,x
        lda KEYW
        inca
        anda #31
        cmpa KEYR
        beq .r                  ; full
        ldx #KEYBUF
        pshs a
        lda KEYW
        stb a,x
        puls a
        sta KEYW
.r:     puls a,x,pc

; A key from the buffer in B; carry set if there is none.
        org auto
keyget: pshs cc,a,x
        orcc #50h
        lda KEYR
        cmpa KEYW
        beq .none
        ldx #KEYBUF
        ldb a,x
        inca
        anda #31
        sta KEYR
        puls cc,a,x
        andcc #0FEh
        rts
.none:  puls cc,a,x
        orcc #01h
        rts

        org auto
; ---------------------------------------------------------------- timer (NMI)
timer:  ldx #T1+3
        ldu #limtab
.l:     inc ,x                  ; the clock
        lda ,x
        cmpa ,u+
        blo .al
        clr ,x
        leax -1,x
        cmpx #T1-1
        bne .l
        lda TC                  ; midnight
        bita #08h
        beq .al
        lda #40h
        bsr attn
.al:    lda TC                  ; the alarm
        bita #01h
        beq .t2
        ldd T1
        cmpd T1I
        bne .t2
        ldd T1+2
        cmpd T1I+2
        bne .t2
        lda #10h
        bsr attn
.t2:    ldd T2                  ; the down counter
        bne .dec
        ldd T2+2
        beq attnr
.dec:   ldd T2+2
        bne .lo
        ldd T2
        subd #1
        std T2
        clra
        clrb
.lo:    subd #1
        std T2+2
        bne attnr
        ldd T2
        bne attnr
        ldd T2D                 ; at 0: reload, interrupt
        std T2
        ldd T2D+2
        std T2+2
        lda TC
        bita #02h
        beq attnr
        bita #04h
        beq .int
        anda #0FDh              ; one shot
        sta TC
.int:   lda #20h
; STATUS bits A for the main CPU, and ATTENTION
attn:   ora SH_STAT
        sta SH_STAT
        lda ATTN
attnr:  rts
limtab: fcb 50,60,60,24         ; 20ms, seconds, minutes, hours

        org auto
; ---------------------------------------------------------------- commands
; INKEY 29: +3 bit 0 wait, bit 1 empty the buffer first; returns +3 the key,
; +4 1 (a key) or 0
inkey:  lda SH_DAT
        bita #02h
        beq .w
        ldb KEYW
        stb KEYR
.w:     lbsr keyget
        bcc .got
        lda SH_DAT
        bita #01h
        beq .none
        tst ABORT
        bne .none
        lbsr idle
        bra .w
.got:   stb SH_DAT
        lda #1
        sta SH_DAT+1
        rts
.none:  clr SH_DAT
        clr SH_DAT+1
        rts

; PF key A (1-10) -> U = its string's entry
        org auto
pfent:  lbsr chk
        fcb 1,10,44h
        deca
        ldb #16
        mul
        addd #PFTBL
        tfr d,u
        ldx #SH_DAT+2
        rts

; DEFPF 2A: +3 the key (1-10), +4 N (0-15), +5 the string
        org auto
defpf:  lda SH_DAT
        lbsr pfent
        ldb SH_DAT+1
        cmpb #15
        lbhi err42
        stb ,u+
        lbsr memcpy
        lbra pfshow

; GETPF 2B: +3 the key; returns +3 the key, +4 N, +5 the string
        org auto
getpf:  lda SH_DAT
        lbsr pfent
        ldb ,u+
        stb SH_DAT+1
        exg x,u
        lbra memcpy

; INTCTL 2C: +3 bit 1 PF10, bit 0 PF9, +4 bits 7-0 PF8-PF1: these keys interrupt
        org auto
intctl: ldd SH_DAT
        std PFIH
        rts

; SETIME 3D: +3 which (bit 0 TC, 1 T1, 2 T1-I, 3 T2, 4 T2-D), +4 TC, +5 T1,
; +9 T1-I, +D T2, +11 T2-D (the same order as in the work area from TC)
        org auto
setime: inc TACC
        lda SH_DAT
        sta TMP
        ldx #SH_DAT+1
        ldu #TC
        lsr TMP
        bcc .n0
        lda ,x
        sta ,u
.n0:    leax 1,x
        leau 1,u
        lda #4
        sta TMP+1
.blk:   lsr TMP
        bcc .skip
        ldb #4
        lbsr memcpy
        bra .next
.skip:  leax 4,x
        leau 4,u
.next:  dec TMP+1
        bne .blk
        clr TACC
        rts

; GETIME 3E: returns +4 TC, +5 T1, +9 T1-I, +D T2, +11 T2-D
        org auto
getime: inc TACC
        ldx #TC
        ldu #SH_DAT+1
        ldb #17
        lbsr memcpy
        clr TACC
        rts

; TEST 3F: from +11: 91h src dst count (copy, 0 = 64KB), 92h addr (jump),
; 93h addr (call), 90h the end
        org auto
test:   ldu #SH_DAT+8
.l:     lda ,u+
        cmpa #90h
        beq .r
        cmpa #91h
        beq .mv
        cmpa #92h
        beq .jmp
        cmpa #93h
        beq .jsr
        lda #45h
        lbra cmderr
.mv:    ldx ,u++
        ldy ,u++
        ldd ,u++
        pshs u
        tfr d,u
.m:     lda ,x+
        sta ,y+
        leau -1,u
        cmpu #0
        bne .m
        puls u
        bra .l
.jmp:   jmp [,u]
.jsr:   ldx ,u++
        pshs u
        jsr ,x
        puls u
        lbsr dpd0
        bra .l
.r:     rts

; CONT 64: the rest of the last command's data. Output: +1 S', +3 N, +4 the data.
; Input: returns +1 S', +3 N, +4 the data.
        org auto
cont:   ldx #SH_DAT+1
        lda XFDIR
        cmpa #1
        beq .out
        cmpa #2
        beq .in
        lda #45h
        lbra cmderr
.out:   ldb SH_DAT
        ldu XFFN
        lbra eachgo
.in:    ldb #123
        lbra sendout
