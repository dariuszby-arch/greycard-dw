# Greycard DW – ustalenia 15.12.2026

## Baza
DW5, commit df13d316275d4d36b6e43c06dccd37562e0f6462, kompilacja https://github.com/dariuszby-arch/greycard-dw/actions/runs/49502698434 zakończona sukcesem. Użytkownik potwierdził poprawne działanie Windows; brak potwierdzenia pełnych testów DW5 na MX Linux. DW4 zachować jako wersję awaryjną. Nie pogarszać jakości, wydajności, obsługi JPEG XL, neutralnego wczytywania ani zgodności histogramu i kolorów. Zachować FFmpeg wewnątrz dystrybucji programu.

## DW6 – automatyczne odświeżanie dolnego panelu miniatur
W DW5 zewnętrzne skopiowanie zdjęcia do aktualnie otwartego katalogu nadal nie odświeża panelu. Sprawdzić istniejący mechanizm active_folder i przyczynę błędu przed zmianami. Monitorować dodanie, usunięcie, zmianę nazwy, nadpisanie i eksport do bieżącego katalogu, także JPEG XL. Aktualizować tylko zmienione miniatury, zachować zaznaczenie, przewijanie i edycję. Uwzględnić zakończenie kopiowania, grupowanie zdarzeń i minimalne obciążenie CPU. Bez restartu ani ponownego otwierania katalogu. Windows i MX Linux.

## DW6 – Światło / Auto
- Ustawienie „Blokuj przycisk Auto dla plików innych niż RAW”, domyślnie zaznaczone.
- Zaznaczone: Auto dla non-RAW oraz suwak intensywności nieaktywne.
- Odznaczone: Auto dla non-RAW oraz suwak aktywne.
- Intensywność 0–100%, domyślnie 30%, wyłącznie dla non-RAW (TIFF, JPEG, JPEG XL, PNG i pozostałe obsługiwane formaty). Oba ustawienia trwałe.
- Dotychczasowy algorytm RAW pozostaje bez zmian; suwak nie wpływa na RAW.
- Najpierw zbadać istniejący algorytm i powód blokady; opracować delikatniejszą korekcję RGB, uwzględniając ICC i głębię bitową, chroniąc światła, cienie i barwy.
- Korekcja wyłącznie po kliknięciu Auto; neutralne wczytywanie bez samoczynnych zmian. 0% nie zmienia obrazu. Zweryfikować 30% na rzeczywistych zdjęciach.

## DW6 – błąd odczytu JPEG XL w sekcji „Selekcja”
Potwierdzony przez użytkownika objaw DW5: główny podgląd odczytuje JXL poprawnie, natomiast sekcja Selekcja zgłasza błąd odczytu. Dokładna treść błędu i przyczyna w kodzie nie są jeszcze ustalone. Porównać ścieżki dekodowania, rozpoznawania formatu i generowania miniatur; wykorzystać sprawdzony dekoder z głównego podglądu, jeśli analiza to potwierdzi. Sprawdzić .jxl/.JXL, miniatury i pełny podgląd, pliki stratne i bezstratne, 8/16 bit, ICC oraz Windows i MX Linux. Nie zmieniać działającego dekodera głównego podglądu ani eksportu. Zadanie do wykonania, nie gotowa poprawka.

### Diagnoza kodu DW5 (15.12.2026)
Potwierdzona niespójność: crates/greycard-ui/src/cull.rs:1085–1103 (decode_keeping) wywołuje camera_picture / camera_picture_at_least, które prowadzą do crates/greycard-engine/src/camera.rs:34–67 (camera_picture_sized). Ta funkcja ma specjalną ścieżkę HEIF, lecz nie JXL; JXL trafia do ogólnego ImageReader i picture_decoder. W crates/greycard-core/src/picture.rs:902–912 edytor używa bezpośrednio jxl::decode; istnieje publiczne jxl_samples_path (888–891). W picture/jxl.rs:158 i dalej komentarz ostrzega przed ogólnym budżetem pamięci niedostosowanym do płaszczyzn float JXL. Dokładny błąd wykonania nadal wymaga reprodukcji; sam brak specjalnej ścieżki nie dowodzi konkretnego błędu limitu pamięci, ponieważ istnieje także hook JXL.

Proponowana poprawka: w camera_picture_sized przed ogólnym dekoderem rozpoznać rozszerzenie jxl bez rozróżniania wielkości liter, wywołać jxl_samples_path, przekazać ICC do ToSrgb::of_profile, zwrócić RGB8 i Orientation::Normal (dekoder już obraca obraz). Dla dużych zdjęć rozważyć jxl_thumbnail_path dla widoku pomniejszonego, zachowując pełną rozdzielczość dla 1:1 i poprawne wymiary źródła. Testować obie ścieżki, ICC, orientację, limity pamięci, RAW i pozostałe formaty. Nie ingerować w działający eksport ani główny dekoder. Kod poprawki nie został jeszcze wdrożony ani skompilowany.

## Testy akceptacyjne
Windows i MX Linux: zewnętrzne kopiowanie, usuwanie, zmiana nazwy, nadpisanie, eksport i duże pliki JXL; zachowanie zaznaczenia i edycji. Sprawdzić oba stany blokady, trwałość ustawień, intensywności 0/30/100%, neutralne wczytywanie, 8/16 bit, ICC, histogram oraz brak regresji RAW i wydajności JPEG XL.

## Niezależna ścieżka upstream
Zgłoszenie https://github.com/jessolmstead/greycard/issues/421. Przed implementacją zweryfikować oryginalną odpowiedź autora i możliwości jixel. Według dotychczasowego raportu do sprawdzenia: lossy/lossless, 8/16 bit, ICC, EXIF/XMP, BSD-3-Clause lub Apache-2.0, bez zależności C/C++/CMake i AGPL; aktualny master upstream, osobne PR odczytu i eksportu, wzorzec WebP, menu, kolejka, CLI, testy i Signed-off-by. Nie zastępować działającego DW5 eksperymentalną implementacją upstream. Monitorować nowe odpowiedzi autora bez powtórzeń.

Status: zatwierdzony plan, nie wykonane zmiany funkcjonalne.
