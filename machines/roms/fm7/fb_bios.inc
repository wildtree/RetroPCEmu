; F-BASIC: the BIOS and all it calls, kept together at F180h-FBF3h
; (included by fbasic30.asm).
;
; Programs that run with the BASIC ROM off copy F176h-FBFFh of it into the RAM there
; and go on calling the BIOS at F17Dh (EXAS-FM, the compiler on a ROM card, and what
; it compiles). So nothing here calls or reads the ROM below F176h, but for BREAK
; while a cassette is read, which turns the ROM on and goes back to BASIC.
;
; The work area it uses: page 0 (DP = 0), SUBBUF and OUTBUF.

        org 0F180h
; ---------------------------------------------------------------- sub system
; Halt the sub system once it is not busy.
subhlt: lda SUBCTL
        bmi subhlt
        lda #80h
        sta SUBCTL
.w:     lda SUBCTL
        bpl .w
        rts

; Send B bytes (1-128) from U to the shared RAM from +0 and let the sub system run
; the command. A, B, X, U kept. The wait for the last command to finish takes the
; interrupts as the caller lets them in (a game's timer music plays on while the
; sub system draws); the shared RAM is written with them off.
subsnd: pshs cc,d,x,u
.w:     lda SUBCTL
        bmi .w
        orcc #50h
        bsr subhlt
        ldx #SHARED
.c:     lda ,u+
        sta ,x+
        decb
        bne .c
        clr SUBCTL
        puls cc,d,x,u,pc

; Wait for the sub system to finish and copy the shared RAM (128 bytes) to SUBBUF.
; Returns A = its error (+0 bits 6-0).
subrcv: pshs cc,b,x,u
.w:     lda SUBCTL              ; (as subsnd)
        bmi .w
        orcc #50h
        bsr subhlt
        ldx #SHARED
        ldu #SUBBUF
        ldb #128
.c:     lda ,x+
        sta ,u+
        decb
        bne .c
        lda #80h
        sta SHARED
        clr SUBCTL
        lda SUBBUF
        anda #7Fh
        puls cc,b,x,u,pc

; Send SUBBUF (B bytes) and wait for the answer in SUBBUF; A = the error.
subcmd: lbsr outfl
subcm2: clr SUBBUF
        clr SUBBUF+1
        ldu #SUBBUF
        bsr subsnd
        bra subrcv

; Send the characters waiting (PUT). All registers kept.
outfl:  pshs cc,d,x,u
        ldb OUTCNT
        beq .r
        stb OUTBUF+3
        clr OUTBUF
        clr OUTBUF+1
        lda #03h
        sta OUTBUF+2
        addb #4
        ldu #OUTBUF
        lbsr subsnd
        clr OUTCNT
.r:     puls cc,d,x,u,pc

; ---------------------------------------------------------------- keyboard
; A key from the sub system's buffer: A = the code, carry set if there is none
; (DB6Dh).
keyget: pshs b,x,u
        clrb
.k:     lda #29h
        sta SUBBUF+2
        stb SUBBUF+3
        ldb #4
        lbsr subcmd
        lda SUBBUF+3
        tst SUBBUF+4
        bne .got
        orcc #01h
        puls b,x,u,pc
.got:   andcc #0FEh
        puls b,x,u,pc

; ---------------------------------------------------------------- BIOS
; The BIOS (JSR [FBFAh], JSR F17Dh): X = the request block (RCB), +0 the request.
; Returns RCB+1 = the error (0: none) with the carry set on an error; the other
; registers are kept, CC's E, F and I too.
bios:   pshs u,y,x,dp,d,cc
        orcc #50h
        clra
        tfr a,dp
        inc BIOSF
        ldb ,x
        cmpb #1Bh
        bhi .bad
        cmpb #10h               ; the sub system's requests (10h-14h): the
        blo .go                 ; interrupts as the caller had them (subsnd)
        cmpb #14h
        bhi .go
        lda ,s
        ora #0AFh
        tfr a,cc
.go:    lslb
        ldu #.tab
        jsr [b,u]
.fin:   dec BIOSF
        ldx 4,s
        sta 1,x
        ldb ,s
        andb #0FEh
        tsta
        beq .ok
        orb #01h
.ok:    stb ,s
        puls cc,d,dp,x,y,u,pc
.bad:   lda #01h
        bra .fin
.tab:   fdb bianal, bimotr, bictw, bictr, binone, biprt, binone, binone
        fdb bidsk8, bidsk9, bidska, bizero, bibon, biboff, biprt, biprt
        fdb bisout, bisin, biinp, biinpc, biout, bikey, bikanj, biprt
        fdb bizero, bizero, bizero, bizero

bizero: clra
        rts
binone: lda #0Ah                ; no bubble memory
        rts
biprt:  lda #33h                ; no printer: busy
        rts
bianal: lda #0FFh               ; no A/D converter board
        sta 4,x
        clra
        rts
bimotr: lda 2,x
        inca
        bne .off
        lbsr motron
        clra
        rts
.off:   lbsr motrof
        clra
        rts
bictw:  lda 2,x
        lbsr cwbyte
        clra
        rts
bictr:  lbsr crbyte
        sta 2,x
        clra
        rts
bidsk8: jmp 0FE02h
bidsk9: jmp 0FE05h
bidska: jmp 0FE08h
bibon:  lda #81h                ; speaker on, the tone on
        sta IRQST
        clra
        rts
biboff: lda #01h
        sta IRQST
        clra
        rts

; SUBOUT: +2 the data, +4 its length (1-128), from the shared RAM's +0
bisout: lbsr outfl
        ldd 4,x
        beq .bad
        cmpd #128
        bhi .bad
        ldu 2,x
        lbsr subsnd
        clra
        rts
.bad:   lda #01h
        rts

; SUBIN: as SUBOUT, then the shared RAM (+6: up to that many bytes) to the data
bisin:  bsr bisout
        tsta
        bne .r
        pshs x
        lbsr subrcv
        puls x
        pshs a
        ldd 6,x
        beq .e
        cmpd #128
        bls .n
        ldb #128
.n:     ldy #SUBBUF
        ldu 2,x
.c:     lda ,y+
        sta ,u+
        decb
        bne .c
.e:     puls a
.r:     rts

; INPUT / INPUTC: +2 the data (the prompt, then the answer), +4 the prompt's
; length (then the answer's), +6 the buffer's length. The answer: the end key,
; 12h, X, Y, the characters.
biinp:  lda #04h
        bra biin
biinpc: lda #05h
biin:   pshs a
        lbsr outfl
        lda 5,x
        cmpa #124
        bls .l
        lda #124
.l:     sta SUBBUF+3
        puls a
        sta SUBBUF+2
        ldu 2,x
        ldy #SUBBUF+4
        ldb SUBBUF+3
        beq .s
.p:     lda ,u+
        sta ,y+
        decb
        bne .p
.s:     ldb SUBBUF+3
        addb #4
        pshs x
        lbsr subcm2
        puls x
        ldu 2,x                 ; the answer
        lda SUBBUF+3
        sta ,u+
        ldd #1
        std 4,x
        ldb SUBBUF+4
        ldy #SUBBUF+5
.blk:   tstb
        beq .more
.c:     pshs b
        ldd 4,x
        cmpd 6,x
        puls b
        bhs .ovf
        lda ,y+
        sta ,u+
        pshs b
        ldd 4,x
        addd #1
        std 4,x
        puls b
        decb
        bne .c
.more:  lda SUBBUF+1
        bpl .ok
        lda #64h
        sta SUBBUF+2
        ldb #3
        pshs x,u
        lbsr subcm2
        puls x,u
        ldb SUBBUF+3
        ldy #SUBBUF+4
        bra .blk
.ok:    clra
        rts
.ovf:   lda #4Fh
        rts

; OUTPUT: +2 the characters (orders too), +4 their count
biout:  lbsr outfl
        ldu 2,x
        ldd 4,x
        std TMP4
.blk:   ldd TMP4
        beq .ok
        cmpd #120
        bls .n
        ldd #120
.n:     stb SUBBUF+3
        pshs b
        ldd TMP4
        subb ,s
        sbca #0
        std TMP4
        puls b
        ldy #SUBBUF+4
.c:     lda ,u+
        sta ,y+
        decb
        bne .c
        lda #03h
        sta SUBBUF+2
        ldb SUBBUF+3
        addb #4
        clr SUBBUF
        clr SUBBUF+1
        pshs u
        ldu #SUBBUF
        lbsr subsnd
        puls u
        bra .blk
.ok:    lbsr subrcv
        rts

; KEYIN: +2 the buffer: the key, then 1 (a key) or 0; +4 = 2
bikey:  lbsr keyget
        ldu 2,x
        ldb #1
        bcc .k
        clra
        clrb
.k:     std ,u
        ldd #2
        std 4,x
        clra
        rts

; KANJIR: +2 a 32-byte buffer, +4 the JIS code: the 16 x 16 pattern (nothing for a
; code the ROM does not have)
bikanj: ldd 4,x
        lbsr kjnum
        ldu 2,x
        bcs .none
        lslb                    ; the number * 16 + row
        rola
        lslb
        rola
        lslb
        rola
        lslb
        rola
        tfr d,y
        ldb #16
.r:     sty KANJIA
        lda KANJID
        sta ,u+
        lda KANJID+1
        sta ,u+
        leay 1,y
        decb
        bne .r
        clra
        rts
.none:  ldb #32
.z:     clr ,u+
        decb
        bne .z
        clra
        rts

; JIS code D -> the kanji ROM's character number D (system specification 1.17),
; carry set if the ROM has no such character
kjnum:  cmpb #21h
        blo .no
        cmpb #7Eh
        bhi .no
        std TMP5                ; j1, j2
        lsrb                    ; g = j2 >> 5
        lsrb
        lsrb
        lsrb
        lsrb
        stb CNT1
        cmpa #21h
        blo .no
        cmpa #27h
        bls .sym
        cmpa #30h
        blo .no
        cmpa #4Fh
        bhi .no
        lsra                    ; (g + 1 + 3 * ((j1 >> 4) - 3)) * 200h
        lsra
        lsra
        lsra
        suba #3
        ldb #3
        mul
        addb CNT1
        incb
        lslb
        tfr b,a
        ldb TMP5
        andb #0Fh
        bra .add
.sym:   pshs x                  ; (0, 200h, 100h)[g - 1]
        ldx #.blk-1
        ldb CNT1
        lda b,x
        puls x
        ldb TMP5
        andb #07h
.add:   pshs a                  ; + row * 20h + (j2 & 1Fh)
        lda #20h
        mul
        adda ,s+
        pshs d
        ldb TMP5+1
        andb #1Fh
        clra
        addd ,s++
        andcc #0FEh
        rts
.no:    orcc #01h
        rts
.blk:   fcb 0, 2, 1

; ---------------------------------------------------------------- cassette
; System specification 1.12.4: a bit is one cycle, 2400 Hz for 0 and 1200 Hz for
; 1 (high, then low); a byte is a start bit (0), the bits from bit 0, two stop
; bits (1). The timing is for the 2 MHz clock.
motron: lda CASOSH              ; D778h
        ora #02h
        sta CASOSH
        sta CASOUT
        lda MOTORF
        ora #80h
        sta MOTORF
        rts
motrof: lda CASOSH              ; D77Bh
        anda #0FDh
        sta CASOSH
        sta CASOUT
        lda MOTORF
        anda #7Fh
        sta MOTORF
        rts

; Write the byte A. All registers kept.
cwbyte: pshs cc,d,x
        orcc #50h
        clra                    ; the start bit
        bsr cwbit
        lda 1,s
        ldb #8
.b:     pshs d
        anda #01h
        bsr cwbit
        puls d
        lsra
        decb
        bne .b
        lda #1                  ; two stop bits
        bsr cwbit
        lda #1
        bsr cwbit
        puls cc,d,x,pc

; One bit (A bit 0): a cycle of 2400 Hz (0) or 1200 Hz (1)
cwbit:  ldx #47                 ; half a cycle: 416 or 833 cycles
        tsta
        beq .h
        ldx #99
.h:     pshs x
        lda CASOSH
        ora #01h
        sta CASOUT
.d1:    leax -1,x
        bne .d1
        puls x
        anda #0FEh
        sta CASOUT
.d2:    leax -1,x
        bne .d2
        rts

; Read a byte into A (waits for a start bit). BREAK: "Abort" (D678h).
crbyte: pshs b,x
.st:    bsr crbit
        bcs .st
        ldb #8
.b:     pshs b
        bsr crbit
        puls b
        rora
        decb
        bne .b
        puls b,x,pc

; Read a bit into the carry (by the length of its high half)
crbit:  pshs a
.w1:    lda FIRQST
        bita #02h
        beq .brk
        lda CASIN
        bmi .w1
.w2:    lda FIRQST
        bita #02h
        beq .brk
        lda CASIN
        bpl .w2
        ldx #0
.c:     leax 1,x                ; 13 cycles a turn: 0 is about 32, 1 about 64
        lda CASIN
        bmi .c
        cmpx #48                ; the carry = the bit
        bhs .one
        andcc #0FEh
        puls a,pc
.one:   orcc #01h
        puls a,pc
.brk:   lda ROMSEL              ; (the BASIC ROM on, if this is the copy in RAM)
        jmp abortt
        assert $ <= 0FBF4h, "the BIOS goes past FBF3h"
