; F-BASIC: reserved words (included by fbasic30.asm).
;
; In token order: each word's last character has bit 7 set. Tokens 80h-F3h are
; the statements and the other words, FFh 80h-B4h the functions. The disk BASIC's
; words (E8h-EDh, FFh ABh-B3h) are not reserved in ROM mode: they hold a word
; nothing typed can match (7Fh).

        org auto
stwords:
        fcc "EN","D"|80h            ; 80
        fcc "FO","R"|80h
        fcc "NEX","T"|80h
        fcc "DAT","A"|80h
        fcc "DI","M"|80h
        fcc "REA","D"|80h
        fcc "LE","T"|80h
        fcc "G","O"|80h
        fcc "RU","N"|80h            ; 88
        fcc "I","F"|80h
        fcc "RESTOR","E"|80h
        fcc "RETUR","N"|80h
        fcc "RE","M"|80h
        fcb 27h|80h                 ; '
        fcc "STO","P"|80h
        fcc "ELS","E"|80h
        fcc "TRO","N"|80h           ; 90
        fcc "TROF","F"|80h
        fcc "SWA","P"|80h
        fcc "DEFST","R"|80h
        fcc "DEFIN","T"|80h
        fcc "DEFSN","G"|80h
        fcc "DEFDB","L"|80h
        fcc "O","N"|80h
        fcc "HARD","C"|80h          ; 98
        fcc "RENU","M"|80h
        fcc "EDI","T"|80h
        fcc "ERRO","R"|80h
        fcc "RESUM","E"|80h
        fcc "AUT","O"|80h
        fcc "DELET","E"|80h
        fcc "TER","M"|80h
        fcc "WIDT","H"|80h          ; A0
        fcc "UNLIS","T"|80h
        fcc "MO","N"|80h
        fcc "LOCAT","E"|80h
        fcc "CL","S"|80h
        fcc "CONSOL","E"|80h
        fcc "PSE","T"|80h
        fcc "PRESE","T"|80h
        fcc "MOTO","R"|80h          ; A8
        fcc "SKIP","F"|80h
        fcc "SAV","E"|80h
        fcc "LOA","D"|80h
        fcc "MERG","E"|80h
        fcc "EXE","C"|80h
        fcc "OPE","N"|80h
        fcc "CLOS","E"|80h
        fcc "FILE","S"|80h          ; B0
        fcc "CO","M"|80h
        fcc "KE","Y"|80h
        fcc "PAIN","T"|80h
        fcc "BEE","P"|80h
        fcc "COLO","R"|80h
        fcc "LIN","E"|80h
        fcc "DE","F"|80h
        fcc "POK","E"|80h           ; B8
        fcc "PRIN","T"|80h
        fcc "CON","T"|80h
        fcc "LIS","T"|80h
        fcc "CLEA","R"|80h
        fcc "RANDOMIZ","E"|80h
        fcc "WHIL","E"|80h
        fcc "WEN","D"|80h
        fcc "NE","W"|80h            ; C0
        fcc "GE","T"|80h
        fcc "PU","T"|80h
        fcc "CIRCL","E"|80h
        fcc "CONNEC","T"|80h
        fcc "SYMBO","L"|80h
        fcc "GCURSO","R"|80h
        fcc "BUBIN","I"|80h
        fcc "BUB","W"|80h           ; C8
        fcc "BUB","R"|80h
        fcc "KIL","L"|80h
        fcc "INTERVA","L"|80h
        fcc "TAB","("|80h
        fcc "T","O"|80h
        fcc "SU","B"|80h
        fcc "F","N"|80h
        fcc "SPC","("|80h           ; D0
        fcc "USIN","G"|80h
        fcc "US","R"|80h
        fcc "ER","L"|80h
        fcc "ER","R"|80h
        fcc "OF","F"|80h
        fcc "THE","N"|80h
        fcc "NO","T"|80h
        fcc "STE","P"|80h           ; D8
        fcb '+'|80h
        fcb '-'|80h
        fcb '*'|80h
        fcb '/'|80h
        fcb '^'|80h
        fcc "AN","D"|80h
        fcc "O","R"|80h
        fcc "XO","R"|80h            ; E0
        fcc "EQ","V"|80h
        fcc "IM","P"|80h
        fcc "MO","D"|80h
        fcb 5Ch|80h                 ; integer division (the yen sign)
        fcb '>'|80h
        fcb '='|80h
        fcb '<'|80h
        fcb 0FFh,0FFh,0FFh,0FFh     ; E8-ED: the disk BASIC's
        fcb 0FFh,0FFh
        fcc "CHAI","N"|80h          ; EE
        fcc "ERAS","E"|80h
        fcc "LLIS","T"|80h          ; F0
        fcc "LPRIN","T"|80h
        fcc "SOUN","D"|80h
        fcc "PLA","Y"|80h
        fcb 0

        org auto
fnwords:
        fcc "SG","N"|80h            ; FF 80
        fcc "IN","T"|80h
        fcc "AB","S"|80h
        fcc "FR","E"|80h
        fcc "PO","S"|80h
        fcc "SQ","R"|80h
        fcc "LO","G"|80h
        fcc "EX","P"|80h
        fcc "CO","S"|80h            ; 88
        fcc "SI","N"|80h
        fcc "TA","N"|80h
        fcc "AT","N"|80h
        fcc "PEE","K"|80h
        fcc "LE","N"|80h
        fcc "STR","$"|80h
        fcc "VA","L"|80h
        fcc "AS","C"|80h            ; 90
        fcc "CHR","$"|80h
        fcc "CIN","T"|80h
        fcc "CSN","G"|80h
        fcc "CDB","L"|80h
        fcc "FI","X"|80h
        fcc "SPACE","$"|80h
        fcc "HEX","$"|80h
        fcc "OCT","$"|80h           ; 98
        fcc "LO","F"|80h
        fcc "EO","F"|80h
        fcc "PE","N"|80h
        fcc "LEFT","$"|80h
        fcc "RIGHT","$"|80h
        fcc "MID","$"|80h
        fcc "INST","R"|80h
        fcc "SCREE","N"|80h         ; A0
        fcc "ANPOR","T"|80h
        fcc "VARPT","R"|80h
        fcc "STRING","$"|80h
        fcc "RN","D"|80h
        fcc "INKEY","$"|80h
        fcc "INPU","T"|80h
        fcc "CSRLI","N"|80h
        fcc "POIN","T"|80h          ; A8
        fcc "TIM","E"|80h
        fcc "DAT","E"|80h
        fcb 0FFh,0FFh,0FFh,0FFh,0FFh ; AB-B3: the disk BASIC's
        fcb 0FFh,0FFh,0FFh,0FFh
        fcc "LPO","S"|80h           ; B4
        fcb 0

; Abbreviations (grammar manual 1.6.3): the letters before the ".", then the
; token (87h is followed by a second token).
        org auto
abbrev: fcc "C"
        fcb '.'|80h, 0BAh
        fcc "LO"
        fcb '.'|80h, 0ABh
        fcc "SA"
        fcb '.'|80h, 0AAh
        fcc "SK"
        fcb '.'|80h, 0A9h
        fcc "ME"
        fcb '.'|80h, 0ACh
        fcc "GOS"
        fcb '.'|80h, 87h, 0CEh
        fcc "GO"
        fcb '.'|80h, 87h, 0CDh
        fcc "RET"
        fcb '.'|80h, 8Bh
        fcc "RNDM"
        fcb '.'|80h, 0BDh
        fcc "LOC"
        fcb '.'|80h, 0A3h
        fcc "COL"
        fcb '.'|80h, 0B5h
        fcc "M"
        fcb '.'|80h, 0A8h
        fcc "R"
        fcb '.'|80h, 88h
        fcc "L"
        fcb '.'|80h, 0BBh
        fcc "CONS"
        fcb '.'|80h, 0A5h
        fcc "W"
        fcb '.'|80h, 0A0h
        fcb 0
