# DW9: automatyczna kompresja JPEG XL pod limit rozmiaru

## Baza i decyzja

Podstawa DW8: tag v0.14.1-dw8, commit b4fa509136c9ed61fae7bd8730bd4705ff5d076a.
15 458 zmierzonych plików JXL, 1105 odrębnych źródeł, 1103 pełne krzywe
Q50,60,70,75,80,85,90,92,94,95,96,97,98,99. 16 bit RGB, effort 7,
Windows, sRGB i żądany ICC. Dwie niekompletne serie są pominięte.
Oryginalna baza pomiarowa oraz pliki użytkownika **nie są umieszczane w repo**.
Generowane są tylko dwie 14-elementowe zagregowane krzywe i opis ich pochodzenia.

Próby zewnętrzne JXL_Predictor_DW: 46 pełnych zdjęć już znanych bazie,
184 zaakceptowane eksporty, 544 próby (jedna w toku), limit 10 MB.
Metoda C (Q85): 2,50 prób i 22,47 s średnio; D: 2,50 prób, 21,91 s
eksportów + 3,11 s analizy. Nie jest to niezależna walidacja nowych zdjęć.
Zamiast ciężkiego modelu drzew i zewnętrznej miniatury DW9 korzysta z
gotowych wymiarów renderu, zagregowanej krzywej bajtów/piksel i pomiarów
własnego kodera. Zmniejsza to narzut i nie wymaga zależności.

Pomocnicza walidacja grupowa 5-fold na 1103 seriach na 7 limitach
(2, 5, 10, 15, 20, 25, 50 MB), ograniczona do pierwotnych 14 punktów:
start od mediany bajtów/piksel plus kalibracja mierzonych rozmiarów
1,83 prób średnio, start Q85 plus analogiczna korekta 2,42.
W obu wariantach 6281 przypadków mieściło się w limicie i znaleziono
wyniki; w pozostałych siatka nie wystarczała. To symulacja pomocnicza,
nie pomiar prędkości finalnego algorytmu Q1–99. Nowe jakości są
interpolowane w logarytmicznym modelu i zawsze sprawdzane rzeczywiście.

## Implementacja i granice

- Domyślnie limit wyłączony, dawne ustawienia nadal działają.
- Limit dotyczy całego pliku w bajtach, a nie samego strumienia.
- Jeden render; kolejne wywołania tego samego kodera z inną jakością.
- Uwzględnia rzeczywistą długość gotowego kontenera; zapisywany jest
  tylko zachowany, zmierzony bufor, spełniający limit.
- Jakość 1–99, maksymalnie osiem prób, cel 98% limitu. To heurystyka,
  a nie pełny przegląd wszystkich jakości. Przy niemonotoniczności
  może pominąć niektóre możliwe jakości. Przy braku wyniku sprawdza Q1,
  o ile nie sprawdzono wcześniej; brak wyniku zgłasza jako błąd.
- Model wyszkolony na RGB16/effort7 Windows, bez edycji; MX, RGB8,
  szarość, inne profile i eksport po edycji mogą wymagać innej liczby prób.
  Rzeczywista kontrola rozmiaru jest obowiązkowa niezależnie od modelu.
- W trybie limitu ręczna jakość nie wpływa na odcisk kolejki, limit tak.
  Zachowuje się ustawienia w arkuszu i presetach. Stare presety bez limitu
  zachowują poprzednie zachowanie. Opis XMP mówi o trybie i limicie,
  ostateczna jakość jest w logu kodera.
- Nie zmieniono kompresora, ścieżek lossless, ICC ani korekcji DNG.
- Zasoby: poza normalnym kodowaniem przechowywany jest najwyżej jeden
  dodatkowy zaakceptowany bufor; wielkość uwzględniono w budżecie writer.
- Testy wersji DW9 budowane są niezależnie od release/dw8; bez publikacji
  wydania stabilnego.

## Aktualizacja krzywych (opcjonalna; nie wymagana od użytkownika)

```bash
python3 scripts/dw9-size-calibration.py /ścieżka/JXL_wyniki_Windows.zip \
    --output crates/greycard-render/src/export/jxl/size_model.rs
```

Skrypt sprawdza zgodność konfiguracji, unikalność pomiarów, pełne krzywe,
rozmiary i rosnącą charakterystykę median. Nie dodaje do źródeł zdjęć,
identyfikatorów źródeł ani wartości pojedynczych pomiarów.
