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

### Rozszerzony audyt odczytu JXL (15.12.2026)
- Edytor: worker/decode.rs:77–78 używa decode_picture_path; miniatury: worker/thumbs.rs:281–296 używa jxl_thumbnail_path. Zachować te działające ścieżki.
- Lokalne podglądy: crates/greycard-engine/src/previews.rs:243–263, szczególnie 253–257, korzystają z camera_picture_at_least i propagują błąd dla plików graficznych bez fallbacku. Poprawka camera.rs powinna objąć także ten moduł.
- Lightbox: crates/greycard-ui/src/cull/lightbox.rs:76–95, Pick::Camera przekazuje do cull::fetch; ryzyko tego samego błędu przy porównywaniu.
- Graficzny znak wodny: crates/greycard-render/src/watermark.rs:165–168 używa image::open. Sprawdzić, czy JXL ma być obsługiwanym formatem znaku wodnego; jeśli tak, zweryfikować dedykowaną ścieżkę, ICC i zachowanie alfa. Nie zmieniać zakresu funkcji bez potrzeby.
- Import: greycard-ui/src/import.rs korzysta z is_picture_path; rozpoznawanie JXL jest wspólne, nie potwierdza to pełnej poprawności importu.
- Wspólny dekoder jxl-oxide DW5, z osobnymi ścieżkami rozdzielczości i głębi bitowej odpowiednimi dla modułów; nie przebudowywać działającego edytora, miniatur ani eksportu.
- Testy: stratny/bezstratny, 8/16 bit, 24/45/60/100 Mpix, sRGB/Adobe RGB/ProPhoto RGB, orientacja, 1:1, porównywanie kilku zdjęć, lokalne podglądy, EXIF/XMP, RAM, kolory i wydajność, Windows/MX Linux.
- Audyt częściowy: drzewo repozytorium zawiera 609 plików Rust po wstępnym odfiltrowaniu ścieżek test/fixture; wyszukiwanie kodu GitHub zwróciło puste wyniki. Przejrzano kluczowe moduły, nie wszystkie pliki. Przed zamknięciem DW6 wykonać pełny przegląd lokalnego checkoutu wszystkich wywołań ImageReader, image::open, load_from_memory, picture_decoder, camera_picture, list rozszerzeń i alternatywnych dekoderów. Dodatkowe błędy wykonania są ryzykiem, nie potwierdzonymi awariami. Żadna poprawka funkcjonalna nie została jeszcze wdrożona.

## DW6 – maski i zapis GCD: decyzja o pozostawieniu bez zmian
Decyzja użytkownika z 15.12.2026: wycofać z zakresu DW6 modyfikacje mechanizmu masek oraz zapisywania i odtwarzania ich parametrów obróbki. Pozostawić dotychczasowe działanie DW5. Nie jest to już warunek wydania DW6. Zgłoszony wcześniej objaw utraty korekcji maski po eksporcie i powrocie do źródła pozostaje nierozwiązany; nie uznawać go za naprawiony. Pozostałe zadania DW6 pozostają aktualne. Chronić istniejące funkcje i nie wprowadzać regresji zapisu obróbki.

### Archiwum wcześniejszej diagnozy (poza zakresem DW6)
Objaw zgłoszony 15.12.2026: po utworzeniu maski i zmianie jasności oraz innych parametrów, eksporcie pod inną nazwą, przejściu do pliku wynikowego i powrocie do źródła maska pozostaje, ale jej korekcje znikają. Nie jest to zamierzone ograniczenie: greycard-edit/src/edit.rs:241–250 serializuje Adjustment wraz z look, a test adjustments_round_trip_and_the_target_look_is_theirs (1346–1387) wymaga zachowania ekspozycji i nasycenia. Testu jeszcze nie uruchomiono; dokładna przyczyna nieustalona.
- Wymaganie: pełny trwały zapis i odtworzenie wszystkich parametrów obróbki globalnej i lokalnej, wszystkich masek, ich geometrii, komponentów, danych pędzla/AI, nazw, kolejności, aktywności, odwrócenia, intensywności, ekspozycji, kontrastu, świateł/cieni, barw, balansu bieli, krzywych, detali oraz pozostałych obsługiwanych korekcji, historii i migawek. Zachować powiązania z danymi pomocniczymi masek, jeśli są przechowywane poza GCD.
- Zbadać pełny przepływ GUI → Edit → historia → GCD → odczyt → GUI/render. Sprawdzić panel/edit.rs:320–345,385–398,719–746,1009–1049, panel/mask.rs:1857–1893, sparse.rs, line.rs:858–866, sidecar.rs, zapis przed eksportem i zmianą zdjęcia, odświeżanie katalogu oraz różnice względem upstream. Rozróżnić utratę danych na dysku od błędnego odtworzenia panelu. Nie zakładać, że timer lub sparse jest przyczyną bez reprodukcji.
- Zapewnić zatwierdzenie bieżącej korekcji przed eksportem, zmianą zdjęcia, odświeżeniem katalogu i zamknięciem; nie nadpisywać poprawnych ustawień wartościami domyślnymi. Zachować kompatybilność istniejących GCD, neutralny start nowych zdjęć i bezpieczeństwo zapisu; nie zmieniać oryginałów.
- Test regresji: kilka masek o różnych niezerowych parametrach oraz korekcje globalne; eksport pod inną nazwą, natychmiastowe przejście do wyniku i powrót, ponowne otwarcie programu, undo/redo, historia, migawki, odświeżenie folderu. Porównać pełny stan przed/po, zawartość GCD, suwaki i render. RAW, TIFF, JPEG, JXL, PNG oraz inne obsługiwane formaty; Windows i MX Linux. Sprawdzić także błędy zapisu i brak utraty danych. Kryterium akceptacji: żadna korekcja nie znika ani nie zmienia się samoczynnie. Wcześniejszy warunek wydania wycofany.
Status: historyczna propozycja, wycofana z DW6; kod nie zmieniony.

## Testy akceptacyjne
Windows i MX Linux: zewnętrzne kopiowanie, usuwanie, zmiana nazwy, nadpisanie, eksport i duże pliki JXL; zachowanie zaznaczenia i edycji. Sprawdzić oba stany blokady, trwałość ustawień, intensywności 0/30/100%, neutralne wczytywanie, 8/16 bit, ICC, histogram oraz brak regresji RAW i wydajności JPEG XL.

## Niezależna ścieżka upstream
Zgłoszenie https://github.com/jessolmstead/greycard/issues/421. Przed implementacją zweryfikować oryginalną odpowiedź autora i możliwości jixel. Według dotychczasowego raportu do sprawdzenia: lossy/lossless, 8/16 bit, ICC, EXIF/XMP, BSD-3-Clause lub Apache-2.0, bez zależności C/C++/CMake i AGPL; aktualny master upstream, osobne PR odczytu i eksportu, wzorzec WebP, menu, kolejka, CLI, testy i Signed-off-by. Nie zastępować działającego DW5 eksperymentalną implementacją upstream. Monitorować nowe odpowiedzi autora bez powtórzeń.

Status: zatwierdzony plan, nie wykonane zmiany funkcjonalne.
