# Greycard DW 0.14.1 DW1 — JPEG XL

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
Czytnik dodatkowych plików JXL obsługuje nieskompresowane XMP; skompresowane
boxy XMP z innych programów nie są obecnie udostępniane przez adapter.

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
