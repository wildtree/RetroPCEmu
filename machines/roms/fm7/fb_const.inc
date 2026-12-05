; F-BASIC: constants of the arithmetic (included by fb_math.inc), in the double
; precision memory format: exponent (80h + binary exponent, value 0.1mmm x 2^e),
; 7 mantissa bytes with the sign in the top bit. Worked out exactly (Python's
; fractions) and rounded.
CHALF:   fcb 080h,000h,000h,000h,000h,000h,000h,000h  ; 0.5
CONE:    fcb 081h,000h,000h,000h,000h,000h,000h,000h  ; 1
CTEN:    fcb 084h,020h,000h,000h,000h,000h,000h,000h  ; 10
CPI:     fcb 082h,049h,00Fh,0DAh,0A2h,021h,068h,0C2h  ; pi
CPI2:    fcb 081h,049h,00Fh,0DAh,0A2h,021h,068h,0C2h  ; pi/2
C2PI:    fcb 083h,049h,00Fh,0DAh,0A2h,021h,068h,0C2h  ; 2 pi
CI2PI:   fcb 07Eh,022h,0F9h,083h,06Eh,04Eh,044h,015h  ; 1/(2 pi)
CPI6:    fcb 080h,006h,00Ah,091h,0C1h,06Bh,09Bh,02Ch  ; pi/6
CSQR3:   fcb 081h,05Dh,0B3h,0D7h,042h,0C2h,065h,054h  ; sqr(3)
CLN2:    fcb 080h,031h,072h,017h,0F7h,0D1h,0CFh,07Ah  ; ln 2
CILN2:   fcb 081h,038h,0AAh,03Bh,029h,05Ch,017h,0F1h  ; 1/ln 2
CSQH:    fcb 080h,035h,004h,0F3h,033h,0F9h,0DEh,065h  ; sqr(0.5)
CTP12:   fcb 07Fh,009h,030h,0A2h,0F4h,0F6h,06Ah,0B2h  ; tan(pi/12)
C32768:  fcb 090h,000h,000h,000h,000h,000h,000h,000h  ; 32768
CM32768: fcb 090h,080h,000h,000h,000h,000h,000h,000h  ; -32768
C65536:  fcb 091h,000h,000h,000h,000h,000h,000h,000h  ; 65536
C2P32:   fcb 0A1h,000h,000h,000h,000h,000h,000h,000h  ; 2^32
; 10^1, 10^2, 10^4, 10^8, 10^16, 10^32
CE1:     fcb 084h,020h,000h,000h,000h,000h,000h,000h  ; 1E1
CE2:     fcb 087h,048h,000h,000h,000h,000h,000h,000h  ; 1E2
CE4:     fcb 08Eh,01Ch,040h,000h,000h,000h,000h,000h  ; 1E4
CE8:     fcb 09Bh,03Eh,0BCh,020h,000h,000h,000h,000h  ; 1E8
CE16:    fcb 0B6h,00Eh,01Bh,0C9h,0BFh,004h,000h,000h  ; 1E16
CE32:    fcb 0EBh,01Dh,0C5h,0ADh,0A8h,02Bh,070h,0B6h  ; 1E32
; sin x = x P(x^2): 11 terms for double, the last 7 for single, highest degree first
SSIN:    fcb 11,7
         fcb 03Fh,038h,0DCh,077h,0B6h,0E7h,0ABh,08Ch
         fcb 048h,097h,0A4h,0DAh,034h,00Ah,00Ah,0B9h
         fcb 050h,04Ah,096h,03Bh,081h,085h,06Ah,053h
         fcb 058h,0D7h,03Fh,09Fh,039h,09Dh,0C0h,0F9h
         fcb 060h,030h,092h,030h,09Dh,043h,068h,04Ch
         fcb 067h,0D7h,032h,02Bh,03Fh,0AAh,027h,01Ch
         fcb 06Eh,038h,0EFh,01Dh,02Ah,0B6h,039h,09Ch
         fcb 074h,0D0h,00Dh,000h,0D0h,00Dh,000h,0D0h
         fcb 07Ah,008h,088h,088h,088h,088h,088h,089h
         fcb 07Eh,0AAh,0AAh,0AAh,0AAh,0AAh,0AAh,0ABh
         fcb 081h,000h,000h,000h,000h,000h,000h,000h
; atn x = x P(x^2): 14 terms for double, the last 7 for single, highest degree first
SATN:    fcb 14,7
         fcb 07Ch,097h,0B4h,025h,0EDh,009h,07Bh,042h
         fcb 07Ch,023h,0D7h,00Ah,03Dh,070h,0A3h,0D7h
         fcb 07Ch,0B2h,016h,042h,0C8h,059h,00Bh,021h
         fcb 07Ch,043h,00Ch,030h,0C3h,00Ch,030h,0C3h
         fcb 07Ch,0D7h,094h,035h,0E5h,00Dh,079h,043h
         fcb 07Ch,070h,0F0h,0F0h,0F0h,0F0h,0F0h,0F1h
         fcb 07Dh,088h,088h,088h,088h,088h,088h,089h
         fcb 07Dh,01Dh,089h,0D8h,09Dh,089h,0D8h,09Eh
         fcb 07Dh,0BAh,02Eh,08Bh,0A2h,0E8h,0BAh,02Fh
         fcb 07Dh,063h,08Eh,038h,0E3h,08Eh,038h,0E4h
         fcb 07Eh,092h,049h,024h,092h,049h,024h,092h
         fcb 07Eh,04Ch,0CCh,0CCh,0CCh,0CCh,0CCh,0CDh
         fcb 07Fh,0AAh,0AAh,0AAh,0AAh,0AAh,0AAh,0ABh
         fcb 081h,000h,000h,000h,000h,000h,000h,000h
; exp x = P(x): 16 terms for double, the last 9 for single, highest degree first
SEXP:    fcb 16,9
         fcb 058h,057h,03Fh,09Fh,039h,09Dh,0C0h,0F9h
         fcb 05Ch,049h,0CBh,0A5h,046h,003h,0E4h,0E9h
         fcb 060h,030h,092h,030h,09Dh,043h,068h,04Ch
         fcb 064h,00Fh,076h,0C7h,07Fh,0C6h,0C4h,0BEh
         fcb 067h,057h,032h,02Bh,03Fh,0AAh,027h,01Ch
         fcb 06Bh,013h,0F2h,07Dh,0BBh,0C4h,0FAh,0E4h
         fcb 06Eh,038h,0EFh,01Dh,02Ah,0B6h,039h,09Ch
         fcb 071h,050h,00Dh,000h,0D0h,00Dh,000h,0D0h
         fcb 074h,050h,00Dh,000h,0D0h,00Dh,000h,0D0h
         fcb 077h,036h,00Bh,060h,0B6h,00Bh,060h,0B6h
         fcb 07Ah,008h,088h,088h,088h,088h,088h,089h
         fcb 07Ch,02Ah,0AAh,0AAh,0AAh,0AAh,0AAh,0ABh
         fcb 07Eh,02Ah,0AAh,0AAh,0AAh,0AAh,0AAh,0ABh
         fcb 080h,000h,000h,000h,000h,000h,000h,000h
         fcb 081h,000h,000h,000h,000h,000h,000h,000h
         fcb 081h,000h,000h,000h,000h,000h,000h,000h
; ln m = z P(z^2), z = (m-1)/(m+1): 11 terms for double, the last 5 for single, highest degree first
SLOG:    fcb 11,5
         fcb 07Dh,043h,00Ch,030h,0C3h,00Ch,030h,0C3h
         fcb 07Dh,057h,094h,035h,0E5h,00Dh,079h,043h
         fcb 07Dh,070h,0F0h,0F0h,0F0h,0F0h,0F0h,0F1h
         fcb 07Eh,008h,088h,088h,088h,088h,088h,089h
         fcb 07Eh,01Dh,089h,0D8h,09Dh,089h,0D8h,09Eh
         fcb 07Eh,03Ah,02Eh,08Bh,0A2h,0E8h,0BAh,02Fh
         fcb 07Eh,063h,08Eh,038h,0E3h,08Eh,038h,0E4h
         fcb 07Fh,012h,049h,024h,092h,049h,024h,092h
         fcb 07Fh,04Ch,0CCh,0CCh,0CCh,0CCh,0CCh,0CDh
         fcb 080h,02Ah,0AAh,0AAh,0AAh,0AAh,0AAh,0ABh
         fcb 082h,000h,000h,000h,000h,000h,000h,000h
; 10^0 .. 10^16 as 7-byte integers
P10TAB:
         fcb 000h,000h,000h,000h,000h,000h,001h  ; 1E0
         fcb 000h,000h,000h,000h,000h,000h,00Ah  ; 1E1
         fcb 000h,000h,000h,000h,000h,000h,064h  ; 1E2
         fcb 000h,000h,000h,000h,000h,003h,0E8h  ; 1E3
         fcb 000h,000h,000h,000h,000h,027h,010h  ; 1E4
         fcb 000h,000h,000h,000h,001h,086h,0A0h  ; 1E5
         fcb 000h,000h,000h,000h,00Fh,042h,040h  ; 1E6
         fcb 000h,000h,000h,000h,098h,096h,080h  ; 1E7
         fcb 000h,000h,000h,005h,0F5h,0E1h,000h  ; 1E8
         fcb 000h,000h,000h,03Bh,09Ah,0CAh,000h  ; 1E9
         fcb 000h,000h,002h,054h,00Bh,0E4h,000h  ; 1E10
         fcb 000h,000h,017h,048h,076h,0E8h,000h  ; 1E11
         fcb 000h,000h,0E8h,0D4h,0A5h,010h,000h  ; 1E12
         fcb 000h,009h,018h,04Eh,072h,0A0h,000h  ; 1E13
         fcb 000h,05Ah,0F3h,010h,07Ah,040h,000h  ; 1E14
         fcb 003h,08Dh,07Eh,0A4h,0C6h,080h,000h  ; 1E15
         fcb 023h,086h,0F2h,06Fh,0C1h,000h,000h  ; 1E16
