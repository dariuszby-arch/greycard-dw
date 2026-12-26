# Greycard DW10 (0.14.1-dw10) — eksperymentalna wersja Rust

## DW10 — wymiana kodeka JPEG XL

Jixel 0.5.17 (zapis) oraz jxl-rs 0.8.0 (odczyt), bez libjxl i bez dołączonego FFmpeg.
Bazą pozostaje DW9. Zostawiono kontrolę jakości, bezstratności, 8/16 bitów,
EXIF/XMP, limit maksymalny i wszystkie pozostałe funkcje DW9. Wymagany ICC
pozostaje zapisany dla przestrzeni, których Jixel nie umie nazwać bez profilu.
Odczyt jxl-oxide pozostaje jako ograniczona pamięciowo ścieżka zgodności
oraz strumieniowa ścieżka dużych miniatur. Testy porównawcze DW9/DW10 są
niezbędne (model rozmiaru oparto na pomiarach DW9, a Jixel ma inną krzywą).
Jixel może zapisać rozszerzone próbki 8-bitowe jako 8 bitów w trybie
stratnym, gdy każdy 16-bitowy poziom jest wielokrotnością 257.
W trybie bezstratnym biblioteka zachowuje zadane próbki 16-bitowe.

Poniższe sekcje DW1–DW9 opisują historię, nie aktualny backend DW10.

## DW9 — maksymalna wielkość pliku JPEG XL

W panelu eksportu wybierz JPEG XL i włącz **Maksymalna wielkość pliku**.
Ustaw limit w MB (1 MB = 1 000 000 bajtów, 0,1–1000 MB).
Tryb działa na kompresji stratnej; wyłącza ręczną regulację jakości, a
przełączenie na bezstratną dezaktywuje limit. Głębia bitowa, effort,
wybrana przestrzeń, metadane i rozdzielczość pozostają ustawieniami użytkownika.

Algorytm analizuje wymiary gotowego obrazu i krzywe kompresji wyznaczone z
15 458 pomiarów DW8 (1105 źródeł, 1103 kompletne serie). Nie wymaga Pythona,
bibliotek AI, bazy SQLite ani GPU. Każda próba wykorzystuje ten sam, już
wyrenderowany obraz. Kompresor jest dokładnie ten z DW8. Wartość jakości 1–99
dobierana jest adaptacyjnie na podstawie rzeczywistych rozmiarów kompletnego
pliku, włączając ICC/EXIF/XMP. Do ośmiu prób; algorytm może zakończyć wcześniej
po uzyskaniu 98% limitu lub po zacieśnieniu przedziału. Nie gwarantuje
globalnie najwyższej jakości (rozmiar nie zawsze rośnie monotonicznie).
Przy bardzo małym limicie sprawdza też jakości poniżej Q50; te wartości
nie były objęte bazą. Nie skaluje zdjęcia i nie usuwa metadanych.
Jeśli nie znajdzie wyniku mieszczącego się w limicie, zwraca błąd bez
zapisywania wyniku. Nie ma podglądu jakości kompresji JXL.

Przykład CLI: `greycard export input.RW2 output.jxl --jxl-max-mb 10 --jxl-bits 16 --jxl-effort 7`.
Można podać ułamkowe MB, np. 10.5. Flaga jest alternatywą dla
`--jxl-quality` i `--jxl-lossless`. Podanie ręcznej jakości w CLI
wyłącza zapisany limit. Szczegóły: [notes](docs/DW9_JXL_SIZE_PL.md).

Niezmienione: dotychczasowe tryby jakości/bezstratny, szybkość kodera,
polityka ICC, metadane, opcja pominięcia wbudowanej korekcji obiektywu DNG.
Wydanie DW8 pozostaje dostępne osobno.

---

# Greycard DW8 (0.14.1-dw8) — historia

Greycard DW8 ma wspólny numer wersji dla obu platform. [Najnowsze wydanie na GitHubie](https://github.com/dariuszby-arch/greycard-dw/releases/tag/v0.14.1-dw8)

- **MX Linux x86_64** — AppImage oparty na sprawdzonej wersji DW7 FIX1.
- **Windows x64** — wersja przenośna oparta na DW7 FIX2 z szybszym bezstratnym zapisem JPEG XL.

Numer `0.14.1-dw8` znajdziesz na pasku tytułu, w oknie „O programie” i w nazwie paczki.

## DW7 FIX1 — odczyt TIFF 16-bit float

Wersja **0.14.1-dw7-fix1** zawiera poprawkę otwierania plików TIFF 16-bit float oraz generowania ich miniatur i podglądu w Selekcji. Wersję z tą poprawką potwierdzono ręcznie na Windowsie. W GitHub Actions zaliczono test odczytu TIFF-a 12 000 × 8 000 na Windowsie i MX Linuxie. [Wyniki testów poprawki](https://github.com/dariuszby-arch/greycard-dw/actions/runs/50371367322)

Numer **0.14.1-dw7-fix1** znajdziesz na pasku tytułu, w oknie „O programie” i w nazwach paczek. Przed włączeniem nowej wersji zamknij poprzednie okno Greycard DW. [Kompilacje DW7 FIX1](https://github.com/dariuszby-arch/greycard-dw/actions/workflows/dw-packages.yml?query=branch%3Afix%2Fdw7-tiff-16f)

## DW7 (17.12.2026) — wcześniejsza wersja testowa z korekcją geometrii DNG

Rozszerzona instrukcja DW7 w języku polskim i angielskim jest dostępna w formacie DOCX. [Greycard_main_changes.zip](docs/Greycard_main_changes.zip)

Kompilacja [CI nr 26](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49958118482) zakończona sukcesem na obu platformach; kod paczek: `1dba18a35881824090130d0674f69cab26023a68`.

- [MX Linux — AppImage](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49958118482/artifacts/17076073860)
- [Windows x64 — Portable ZIP](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49958118482/artifacts/17077681327)

**Test ręczny (17.12.2026).** Na MX Linux potwierdzono działanie wersji AppImage i przełącznika „Pomiń wbudowaną korekcję geometrii DNG”.

Artefakty są dostępne do 17.03.2027. Rozpakuj pobrany ZIP z GitHub Actions; na MX uruchom znajdujący się w nim plik AppImage, a na Windows rozpakuj również wewnętrzną paczkę programu.

Testy pakietów przeszły: pomijanie geometrii DNG w silniku, zapis ustawienia, odczyt i zapis kontrolki, regresje zapisanych edycji, odświeżanie GUI i JPEG XL 96 Mpix. Start spakowanej wersji także sprawdzono. Pełna kontrola projektu nr 3 zaliczyła Clippy; zatrzymała testy na istniejącym już w DW6 naruszeniu reguły `no_window_test_renames_bare` (`roots/tests/mod.rs:449`, ten sam blob w DW6 i DW7). Dlatego nie oznaczamy całego zestawu jako zaliczonego. Osobna [kontrola nr 4](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49968806946) sprawdza kliknięcie kontrolki z metadanymi debug Slint przed szerszymi testami.


Paczka testowa używa szybszej kompilacji samego interfejsu (UI i Slint:
opt-level 0). Silnik obrazu, renderowanie i kodery zachowują optymalizację
wersji release. Test kliknięcia kontrolki działa w osobnej kompilacji
deweloperskiej z metadanymi Slint; test paczki sprawdza odczyt i zapis ustawienia.

W panelu **Obiektyw** dodano przełącznik **Pomiń wbudowaną korekcję
geometrii DNG**. Domyślnie odznaczony, z zapisem osobno dla każdego
zdjęcia. Odznaczenie przywraca dotychczasowe przetwarzanie.

- Aby sprawdzić DNG bez obu korekcji geometrii, zaznacz nową opcję i
  wyłącz sekcję Obiektyw.
- Aby zastosować sam profil, zaznacz nową opcję, włącz sekcję Obiektyw,
  wybierz właściwy profil oraz włącz Profil i Dystorsję.
- Opcja jest dostępna również przy wyłączonej sekcji Obiektyw i bez
  zainstalowanego profilu. Nie zmienia oryginalnego DNG.
- Podgląd, edytowane miniatury i eksport stosują ten sam wybór.
- Przyczyna zniekształcenia konkretnego DNG z Adobe DNG Converter
  pozostaje do weryfikacji na parze oryginalny RAW / DNG.

Sprawdzona wersja **DW6 FIX2** pozostaje osobnym wydaniem. Użytkownik
potwierdził jej poprawne działanie na Windows i MX Linux; potwierdzenie
MX zapisano 17.12.2026.


## DW6 (15.12.2026)

- Selekcja, Lightbox i lokalne podglądy czytają JPEG XL dekoderem
  używanym w edytorze. Duże pliki mają podglądy o ograniczonym
  rozmiarze i pełną rozdzielczość przy powiększeniu 1:1.
- Dolny pasek aktualizuje katalog także wtedy, gdy edytor wystartował
  po otwarciu pojedynczego zdjęcia. Po wyczyszczeniu katalogu nadal
  obserwuje nowe pliki i odświeża tylko zmienione miniatury.
- Ustawienia → Edycja → Światło zawierają domyślnie zaznaczoną opcję
  „Blokuj przycisk Auto dla plików innych niż RAW”. Po odznaczeniu
  w panelu Światło dostępne są Auto i suwak 0–100%, domyślnie 30%.

## DW5 (15.12.2026) — Windows/JPEG XL i odświeżanie katalogu

Baza DW4 jest dostępna na głównej gałęzi. DW5 FIX1 przeszedł testy
automatyczne Windows i MX Linux w [CI nr 18](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49502698434).

- Windows: szybka ścieżka dla **stratnego standardowego RGB sRGB**.
  Już obrobione próbki 8/16-bit są przesyłane bez powtórnej obróbki do
  własnego FFmpeg 8.0.1 (Gyan, wersja i SHA-256 przypięte w CI).
  Obie binarki `ffmpeg.exe` i `ffprobe.exe` są w podkatalogu
  `dw-ffmpeg` przenośnej paczki; brak zależności od PATH lub instalacji.
  Kompresja jest CPU; Auto dla typowych zdjęć, maks. 8 wątków przy dużych.
  Bez osadzonego ICC pozostaje szybki XYB z surowymi próbkami przez
  potok. Gdy użytkownik żąda osadzenia dokładnego profilu, powstaje
  bezpieczny tymczasowy TIFF z ICC w prywatnym katalogu (usuwanym po
  wyjściu); FFmpeg odczytuje go jako plik, nie przez nieprzewijalny
  potok, i używa Original (-xyb 0). Libjxl w XYB może zgodnie ze
  swoją implementacją zastępować znane ICC strukturalnym opisem sRGB.
  W trybie osadzenia weryfikujemy faktycznie zapisane ICC bajt w bajt.
  Sprawdzamy rozdzielczość, bity, tryb i kolor; EXIF/XMP dodajemy
  do kontenera zgodnie z ustawieniami. Przy niezgodności następuje jawny
  powrót do natywnego libjxl, z Original dla dokładnego ICC.
  Bezstratny, szarość, inne profile i jawnie wymuszony tryb Original pozostają natywne.
  `GREYCARD_JXL_BACKEND=native` wymusza natywny enkoder w teście A/B.
  Log zachowuje `JPEG XL encode:` i osobno pokazuje wybrany backend oraz rzeczywisty tryb.
- MX Linux: natywny enkoder i parametry DW4 bez zmian, bez dodatkowego
  FFmpeg w AppImage (nie korzysta z niego do kompresji JXL).
- Duże JXL: adaptacyjny ograniczony budżet codec max 6 GiB i output max
  1,5 GiB, względem fizycznego RAM oraz wymiarów; weryfikacja wymiarów
  i rozmiarów, nadal bez równoległego pełnego renderowania JXL.
  Przekraczając 32 Mpix miniatura powstaje z wierszy, bez pełnego bufora
  RGB16/RGB8. Małe zdjęcia stosują ścieżkę DW4.
- Otwarty katalog lokalny poza biblioteką oraz płaska gałąź biblioteki:
  oszczędna obserwacja metadanych plików w tle co 900 ms, dwa zgodne
  odczyty przed odświeżeniem. Wykorzystuje istniejący indeks, merge
  listy i cache, zachowując zaznaczenie i edycje. Obserwator korzeni
  nadal działa. Zmiana nazwy/nadpisanie/usunięcie/dodanie plików.
- CI: test 96 Mpix (12000 × 8000 RGB16), budżetu, małych miniatur i
  kolorów, metadanych, porównanie identycznych pikseli native/FFmpeg,
  test mechanizmu debounce oraz start rzeczywiście spakowanej wersji.

Punkt odniesienia Windows (i5-13500H, 4000 × 2667, 16 bit, quality 95,
effort 7, XYB distance 0.55): DW4 CPU 29.7895 s (enkoder 28.3805 s),
FFmpeg 8 wątków 2.249 s, Auto 1.740 s. Dane z testu użytkownika, nie
porównanie identyczności jakości pikselowej. Cel DW5 2–5 s na jego
sprzęcie; wymaga powtórzenia testu z paczki.

### FIX1 po CI nr 17

Windows: surowy sRGB XYB przeszedł próbę kodowania i niezależnego
dekodowania. Błąd dotyczył testu ICC: FFmpeg nie odczytał TIFF z
nieprzewijalnego potoku, a natywny fallback XYB zamienił znany ICC na
opis kolorów. Nie pomijamy kontroli ICC: seekable TIFF i Original
zachowują dokładny profil; lokalny test FFmpeg RGB16 potwierdził
zgodność bajtów ICC. MX: CI przerwał przed uruchomieniem testu 96 Mpix
przez `set -o pipefail` w `sh`; krok ma teraz jawny Bash.
Obie platformy zakończyły kompilację i testy w CI nr 18.

## Historia DW4

# Greycard DW 0.14.1-dw4 — sprawdzona baza MX Linux

## Stan 14.12.2026

- Kod sprawdzonej kompilacji: `f87e53674ac250a804779f84ee9bb57d0300d9a5`; GitHub Actions #14: wszystkie etapy Windows i MX Linux zakończone sukcesem.
- Użytkownik potwierdził na MX Linux prawidłową kolorystykę i wizualnie identyczny histogram po eksporcie oraz ponownym otwarciu zdjęcia. Wynik nie oznacza bezstratności pikselowej ani matematycznej identyczności histogramów.
- Domyślne kodowanie XYB wyłącznie dla stratnego RGB sRGB; jakość 95%, Effort 7, 16 bitów/kanał. Kompresja bezstratna, szarość, szeroki gamut i własne ICC pozostają na dotychczasowej ścieżce. EXIF/XMP/ICC nadal obsługiwane; testy regresji CI przeszły. Pełna praktyczna weryfikacja metadanych i Windows pozostaje do wykonania.
- Tryb porównawczy DW3: `GREYCARD_JXL_MODE=original`. Log `JPEG XL encode:` zawiera tryb, distance, rozmiar i czas.
- Użytkownik akceptuje uzyskaną szybkość. **Nie prowadzić dalszej optymalizacji kodera ani GPU w Greycard bez konkretnej potrzeby i zgody użytkownika.** DW4 stanowi bazę dalszych zmian funkcjonalnych; osobny projekt JPEG-XL GPU DW pozostaje niezależny.

### Pomiary na MX Linux (GTX 1050, 2 GiB VRAM)

Obraz `obraz24.tif`, 6016 × 4016, RGB 16-bit, sRGB, jakość 95%, Effort 7; kompresja na CPU. DW4: XYB, distance 0.5500.

| Pomiar | DW3 | DW4 próba 1 | DW4 próba 2 | DW4 średnia |
|---|---:|---:|---:|---:|
| Przygotowanie obrazu [s] | 6.160 | 4.370 | 4.300 | 4.335 |
| Kodowanie JXL [s] | 9.035 | 3.394 | 3.381 | 3.3875 |
| Cały eksport [s] | 15.320 | 7.770 | 7.680 | 7.725 |
| Plik [B] | 24047423 | 7101064 | 7101064 | 7101064 |

Zaobserwowane przyspieszenie kodowania ~2.67×, eksportu ~1.98×, plik mniejszy o ~70.47%. DW3 miał zmianę suwaka przed eksportem, dlatego nie jest to kontrolowany test identycznych pikseli; wyniki nie izolują wpływu samej zmiany XYB. Zgodność barw i histogramu to ocena użytkownika dla testowanego zdjęcia. Nie potwierdzono poprawy wszystkich przestrzeni barwnych ani wszystkich obrazów.

### Pobieranie DW4

- [MX Linux AppImage](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49341161153/artifacts/16790668105)
- [Windows Portable ZIP](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49341161153/artifacts/16796395688)
- [Kompilacja #14](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49341161153)

Artefakty CI wygasają 14.03.2027. Zachować lokalne kopie pakietów. Poprzedni kod DW3 pozostaje w historii Git i na gałęzi `feat/dw3-neutral-open`.

---

## Dokumentacja historyczna DW3

# Greycard DW 0.14.1 — DW3 (potwierdzona baza MX Linux)

## Aktualny stan — 14.12.2026

- Baza kodu DW3: commit `5e30760fa8d0d742804bea66f45ac28541173859`.
- GitHub Actions #12: Windows i MX Linux zakończone sukcesem, w tym testy JPEG XL, zachowania edycji, neutralnych ustawień oraz odświeżania GUI.
- Poprawiono błąd Rust E0308 w `deliver.rs` (przekazanie referencji `&state`).
- Użytkownik potwierdził dotychczasowe testy praktyczne na MX Linux: „wszystko działa OK”. Szczegółowe wyniki poszczególnych funkcji i praktyczne testy Windows nie zostały jeszcze potwierdzone.
- [Windows Portable ZIP](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49279994273/artifacts/16752244086) · [MX Linux AppImage](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49279994273/artifacts/16751648679) · [Kompilacja #12](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49279994273).
- Pakiety CI mają termin ważności 14.03.2027.

Zmodyfikowana wersja Greycard 0.14.1 autorstwa Jess Olmstead.
Licencja programu: GPL-3.0-or-later. Źródło bazy:
https://github.com/jessolmstead/greycard/tree/v0.14.1

W panelu eksportu wybierz **JPEG XL**. Ustawienia początkowe:
jakość 95%, Effort 7, 16 bitów/kanał, EXIF/XMP/ICC włączone.

- **Jakość 1–100%** to skala kodera; nie jest to procent redukcji pliku.
- **Bezstratny JPEG XL** jawnie włącza kodowanie bezstratne. Suwak jakości
  jest wtedy nieaktywny i pokazuje 100%. Po wyłączeniu wraca poprzednia
  jakość stratna. Samo 100% w trybie stratnym nie daje gwarancji bezstratności.
- **Effort 1–9** reguluje wysiłek kodera niezależnie od jakości.
- **8/16 bitów** wybiera głębię próbek bez pośredniego etapu 8-bit przy 16-bit.
- **EXIF i XMP** mają osobne przełączniki. Polityka metadanych „Brak/None”
  wyłącza obydwa. „Bez edycji/No edit” pomija receptę edycji.
- **Osadź profil/Embed profile** steruje ICC. Bez niego zapis zawiera
  standardowy opis kolorów JXL. Własny profil ICC z pliku wymaga osadzenia.
- Ustawienia zapisują się w ustawieniach programu i profilach eksportu;
  działają też w eksporcie wsadowym.

Kompresja jest częścią programu. Nie trzeba instalować cjxl ani ExifTool.
Pliki .jxl można ponownie otwierać w programie.

## Uruchamianie

**Windows x64:** rozpakuj cały ZIP i uruchom `Greycard_DW.exe`.
Zachowaj towarzyszące biblioteki DLL. To wersja portable, bez instalatora.

**MX Linux 23 x86_64:** nadaj AppImage uprawnienie wykonywania i uruchom.
Jeśli system nie montuje AppImage przez FUSE, uruchom z parametrem
`--appimage-extract-and-run`. ZIP/tar źródeł nie zastępuje paczki programu.

W paczce MX moduły AI korzystają z ONNX Runtime 1.28 dla CPU, zgodnego
ze starszą glibc. Moduł AI WebGPU z oficjalnej paczki wymaga glibc 2.38,
a MX 23 ma 2.36. Renderowanie obrazu nadal może korzystać z GPU. Paczka
Windows zachowuje moduł AI WebGPU z oficjalnej wersji. Nie potwierdzono
wydajności na fizycznym Intel Iris Xe ani GTX 1050 użytkownika.

## Wiersz poleceń

```sh
greycard export wejscie.png wynik.jxl --jxl-quality 95 --jxl-effort 7 --jxl-bits 16
greycard export wejscie.png wynik.jxl --jxl-lossless --jxl-bits 16
greycard export wejscie.png wynik.jxl --jxl-lossy --jxl-quality 90 --jxl-no-exif --jxl-no-xmp
```

W AppImage: poprzedź polecenie `export` parametrem `--cli`.
W Windows narzędzie konsolowe to `greycard.exe`.

## Zakres zachowania metadanych

Program korzysta z istniejących generatorów Greycard. Nie kopiuje bez
analizy wszystkich MakerNotes i dowolnych tagów RAW. Bezstratność dotyczy
wyrenderowanych próbek obrazu, a nie danych matrycy RAW.
Eksport zapisuje nieskompresowane boxy XMP. Dotychczasowy ogólny adapter
JXL nie udostępnia skompresowanych boxów XMP z innych programów. Nowy
bezpośredni dekoder DW2 służy do odczytu obrazu, ICC i EXIF; pełnego
importu XMP przez tę ścieżkę jeszcze nie potwierdzono.

## Budowanie

Rust 1.98+, kompilator C/C++ i CMake. libjxl jest budowany ze źródeł
przypiętych w Cargo.lock. Szczegóły bazy są w `docs/building.md`.

```sh
cargo build --locked --release -p greycard-ui -p greycard-cli
cargo test --locked
cargo clippy --locked --all-targets
cargo fmt --all -- --check
```

Dla MX 23 kompiluj w Debianie 12 / MX 23 albo użyj zgodnego sysroota:
AppImage sam w sobie nie obniża wymaganej wersji glibc.


## DW2 — stan potwierdzony 14.12.2026

- Baza do dalszych prac: commit `52d174250afc3de6b99ea9fc57f97dcc920fadd1`,
  gałąź `fix/dw2-jxl-read`. Użytkownik potwierdził: „Teraz bardzo dobrze działa”.
- DW1 poprawnie zapisywał JXL, lecz odczyt i miniatury w Windows zgłaszały
  błędy. Przesłany plik P1010631.greycard.jxl (6000 × 4000, 16 bitów)
  dekodował się niezależnym dekoderem FFmpeg/libjxl. Pliku nie publikujemy.
- DW2: bezpośrednia ścieżka jxl-oxide 0.12.6 na wzór PhotoCraft DW,
  wspólna dla edytora i miniatur, z ograniczeniami pamięci, serializacją
  dekodowania i nowym kluczem cache miniatur JXL. Dotychczasowy libjxl
  pozostaje enkoderem; dodano pomiar czasu kompresji przez tracing.
- GitHub Actions #9: 5 testów zaliczonych, 0 błędów na każdej platformie
  (4 testy eksportu i 1 regresja odczytu/miniatur, 8/16 bitów,
  stratne/bezstratne, kontrola kolorów). Pakowanie Windows i MX zakończone.
- Pakiety (nazwa wewnętrzna nadal dw1): [Windows](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49191594494/artifacts/16710935085),
  [MX Linux](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49191594494/artifacts/16709373642).
  [Logi kompilacji](https://github.com/dariuszby-arch/greycard-dw/actions/runs/49191594494).
  Potwierdzenie użytkownika nie rozstrzyga osobno testów GUI na MX.

## Następny etap — wydajność JPEG XL (plan, nie implementacja)

1. Zachować sprawdzony dekoder i miniatury DW2 oraz testy regresji.
2. Porównać libjxl i jixel z PhotoCraft DW na tych samych obrazach,
   rozdzielając czas renderowania, kompresji i zapisu. Zmierzyć rozmiar,
   jakość, zużycie RAM i CPU. Dla lossless sprawdzić zgodność próbek.
3. Ocenić dodanie wyboru szybkiego enkodera jixel i zaawansowanego libjxl
   bez regresji jakości, 8/16 bitów, EXIF/XMP/ICC, trybu bezstratnego,
   eksportu wsadowego i zapamiętywania ustawień. Warianty nieobsługiwane
   przez jixel mają korzystać z libjxl, bez cichej utraty metadanych.
4. Sprawdzić wykorzystanie CPU i GPU przy przygotowaniu obrazu.
   Nie zakładać sprzętowej kompresji JXL; jixel i libjxl to ścieżki CPU.
   Testować Windows Intel Iris Xe oraz MX Linux NVIDIA GTX 1050 (2 GiB).
5. Ujednolicić oznaczenia wersji i przygotować oddzielne pakiety Windows
   Portable ZIP, MX Linux AppImage i źródła po zaliczonych testach.


## DW3 — neutralny import i zgodność podglądu z eksportem (plan 14.12.2026)

### Obserwacje i stan diagnostyki

- Użytkownik porównał w Greycard DW2 obrobiony RAW Panasonic S5D
  P1010637.RW2 i ponownie otwarte P1010637.tif oraz P1010637.jxl
  (6000 × 4000). Na dostarczonych zrzutach TIFF i JXL wyglądają
  niemal identycznie, również histogramy RGB; RAW różni się zwłaszcza
  w drobnych detalach roślinności i kształcie histogramu.
  Nie jest to dowód zgodności próbek 16-bitowych ani dowód błędu JXL.
- Podgląd był w trybie Dopasuj; w historii RAW widoczne nastawy Output
  sharpen 79%, 145%, 152% oraz zmiany winiety i kadrowania. W TIFF/JXL
  historia pokazuje Oryginał, wyostrzanie capture jest wyłączone, a
  kilka sekcji edycji pozostaje włączonych (nie dowodzi to korekcji).
  Nie publikować zdjęć ani zrzutów użytkownika.
- Potwierdzone w źródłach DW2: wspólne render_framed dla TIFF/JXL
  16-bit; dla Source::Display brak baseline RAW, zamiast krzywej
  sceny ograniczenie do 0..1; import przez ICC do Rec.2020.
  Domyślne Edit::for_picture powinno wyłączać capture sharpen
  i trzy korekcje profilu obiektywu. Istniejące sidecary mogą
  zachowywać inne nastawy. Zob. docs/notes/152-a-picture-that-is-not-a-raw-takes-no-baseline.md
  i docs/notes/608-a-pictures-lens-corrections-start-off.md.
- Główny histogram i histogram tła krzywych to różne etapy analizy;
  podgląd analizowany w zmniejszonej rozdzielczości (512 px szerokości).
  Skalowanie, LUT monitora, profil wyjściowy i wyostrzanie mogą
  wpływać na porównanie. Promień Output sharpen zależy od pikseli
  obrazu tworzonego na ekranie lub w eksporcie (noty 663, 730, 679).
- Hipotezy do rozdzielenia: różnica CPU/GPU lub skali podglądu,
  konwersja przestrzeni/gamutu, ponowna korekta po imporcie,
  nieprawidłowy ICC, sidecar lub preset. Przyczyna niepotwierdzona.
  Nie zmieniać działającego kodeka JXL na podstawie samych zrzutów.

### Plan funkcji i kryteria akceptacji

1. Dodać w ustawieniach opcję „Neutralny odczyt obrazów innych niż RAW”,
   domyślnie włączoną, zapamiętywaną. Zakres: TIFF, JPEG XL, JPEG,
   PNG, WebP i pozostałe obsługiwane obrazy renderowane.
2. Nowy nieedytowany obraz powinien startować neutralnie: bez automatycznej
   ekspozycji RAW, dodatkowej krzywej tonalnej, kontrastu, nasycenia,
   korekcji obiektywu, wyostrzania, winiety i innych poprawek. Zachować
   prawidłowe zarządzanie ICC, orientację i ręczną edycję. Nie wyłączać
   świadomie zapisanej edycji/sidecarów; nie zmieniać domyślnych RAW.
   Ustalić semantykę przełącznika po diagnostyce, bez maskowania błędu.
3. Najpierw odtworzyć różnicę w oficjalnej bazie i DW2. Porównać
   RAW/TIFF/JXL przy 100% oraz Dopasuj, po zakończeniu renderowania;
   przeprowadzić A/B bez capture/output sharpen, z tym samym ICC,
   rozmiarem, bez dodatkowych presetów i z czystym sidecarem.
   Porównać również w niezależnej przeglądarce zarządzającej ICC.
4. Rozdzielić eksport od importu: porównać bufor renderowania, próbki
   TIFF/JXL lossless po niezależnym dekodowaniu, próbki i profile po
   imporcie oraz finalny podgląd. Testować sRGB, Adobe RGB, Display P3,
   ProPhoto RGB i Rec.2020, 8/16 bitów, obraz syntetyczny i rzeczywiste
   zdjęcie. Histogram liczony w tej samej przestrzeni, skali i na
   tym samym obszarze; porównać RGB, MAE, maksymalny błąd i clipping.
5. Kryterium dla tych samych renderowanych próbek 16-bitowych:
   TIFF i JXL Lossless muszą dać identyczne próbki po dekodowaniu,
   z równoważnym ICC. Neutralny import ma zachować wygląd pliku;
   tolerancje transformacji ICC i podglądu GPU mierzyć oddzielnie.
   Zgodność WYSIWYG podglądu RAW i eksportu sprawdzać przy tej samej
   skali i przestrzeni, bez oczekiwania identyczności różnych metod
   resamplingu. Dodać testy regresji dla CPU/GPU oraz Windows/MX.
6. Zachować DW2 jako działającą bazę; zmiany robić na osobnej gałęzi DW3.
   Plan poprawy wydajności JXL (jixel/libjxl) pozostaje aktualny,
   ale niezależny od diagnozy kolorystyki.

Status historycznego planu: zaakceptowany 14.12.2026. Implementacja opisana poniżej; porównanie WYSIWYG przy różnych skalach pozostaje osobną diagnostyką.


## DW3 — wdrożone zmiany 14.12.2026

- **Ustawienia → Edycja → Neutralny odczyt obrazów innych niż RAW**:
  domyślnie włączony i zapamiętywany, wspólny dla GUI i eksportu CLI.
  Dotyczy początku nowej edycji renderowanego zdjęcia (TIFF, JPEG XL,
  JPEG, PNG oraz pozostałe formaty obsługiwane przez czytnik).
- „Neutralny” oznacza **brak dokładania kolejnej korekcji**, a nie
  usuwanie obróbki zapisanej w pikselach zdjęcia. Otwarty eksport zachowuje
  swój wygląd, ICC i orientację. RAW-y nadal pokazują zapisane wywołanie.
  Istniejące edycje, historia i wersje RAW oraz plików innych niż RAW
  pozostają aktywne. Sam przełącznik niczego nie resetuje i nie zapisuje
  zmian w zdjęciach ani w ich sidecarach.
- Przy włączonej opcji nowy obraz korzysta ze sprawdzonego `for_picture`:
  bez capture sharpen i automatycznych korekcji obiektywu; dodatkowo
  sekcje odszumiania, obiektywu i wyostrzania wyjściowego są wyłączone. Pozostałe
  nastawy startują od wartości bez efektu; włączona sekcja z zerową
  korektą nie oznacza obróbki. Krzywa sceny i ekspozycja bazowa RAW
  nigdy nie są dokładane do już wyrenderowanego obrazu.
- Wyłączenie opcji pozwala świadomie zacząć nową edycję gotowego pliku
  w dotychczasowy sposób DW2, z zerowymi korektami i gotowymi sekcjami.
  Wyłączenie tej opcji nie uruchamia automatycznego wywoływania RAW na TIFF/JXL.
  Opcja działa przy odczycie nowej edycji; dla obrazów już otwartych w sesji
  należy uruchomić program ponownie. Zapisany stan
  obróbki ma pierwszeństwo, niezależnie od ustawienia przełącznika.
- Po udanym eksporcie, także JPEG XL, dolny pasek ponownie pobiera
  miniaturę źródła. Gdy wynik jest już na liście, odświeża jego miniatury
  i podglądy po nadpisaniu, zachowując jego zapisane edycje. Folder wyniku
  dostaje jawne zgłoszenie do indeksu, także gdy nie obejmuje go obserwator
  systemowy. Klucz miniatury jest odczytywany w tle.
- Zachowano dekoder DW2, kodowanie 8/16-bit, EXIF/XMP/ICC i tryby kompresji.
  Zmiany nie dowodzą rozwiązania każdej różnicy histogramu między RAW
  i eksportem przy różnych skalach lub wyostrzaniu. Te porównania należy
  wykonywać w tej samej przestrzeni i skali.

Dodane testy DW3 obejmują zapisane edycje RAW/RW2/CR3 i TIFF/JXL/JPEG/PNG,
wersje, obie pozycje przełącznika, niezmienność sidecarów, zgodność
16-bitowych próbek TIFF/JXL lossless po obróbce i ICC sRGB/Adobe RGB/
Display P3/ProPhoto RGB/Rec.2020 oraz odświeżanie miniatur po eksporcie.


### DW3 — profil ICC i odświeżanie starszych miniatur JPEG XL

Test porównawczy sprawdza te same próbki TIFF/JXL 16-bit lossless po
obróbce i ich ponowny odczyt przez ICC. Czytnik JPEG XL zachowuje teraz
oryginalny profil RGB/szarości zamiast zastępować go profilem wygenerowanym.
Konwersja CMYK nadal korzysta z wynikowego profilu RGB. Zmiana ma osobny
numer interpretacji wejścia JXL: odświeża jego miniatury i podglądy edycji,
bez zmiany kluczy RAW, TIFF, JPEG i pozostałych formatów.

Automatyczne budowanie DW3 obejmuje testy zachowania zapisanych edycji,
kolorów/ICC, cache miniatur po nadpisaniu oraz testy obsługi interfejsu.
Testy GUI korzystają z konfiguracji bez diagnostycznych identyfikatorów
elementów, takiej jak wydawany program; po nich wykonywana jest zwykła,
zoptymalizowana kompilacja pakietów Windows i MX.
