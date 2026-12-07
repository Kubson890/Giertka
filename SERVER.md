# Giertka Arena — Serwer Dedykowany i Docker

## 1. Testowe uruchomienie lokalne (bez Dockera)
```bash
cargo run --no-default-features --bin giertka-server
```
Domyślnie serwer uruchamia się z następującymi portami:
- **UDP `27960`** — ruch gry i zapytania listy serwerów (Server Browser)
- **HTTP `27961`** — panel administratora WWW (`http://localhost:27961`)
- **`./server_data/`** — konfiguracja (`config.json`) i wgrane mapy (`maps/*.json`)

W kliencie gry (`cargo run --bin giertka`) wybierz **MULTIPLAYER (ARENA)** → **127.0.0.1:27960** → **DOŁĄCZ**.
> W trybie Multiplayer edytor poziomów (`F5` / menu pauzy) jest całkowicie zablokowany.

---

## 2. Panel WWW administratora (`http://localhost:27961`)
Z poziomu przeglądarki możesz na żywo:
- **Wgrywać nowe mapy `.json`** metodą *przeciągnij i upuść* (z automatyczną walidacją JSON i automatycznym rozesłaniem nowej mapy do połączonych graczy)
- Przełączać aktywną mapę, zarządzać rotacją map lub usuwać mapy
- Edytować ustawienia serwera: nazwę, MOTD, tryb gry (**Deathmatch** / **Instagib Rail**), limit graczy (`2–32`), limit fragów, czas rundy, czas odrodzenia, skalę grawitacji oraz opcjonalne hasło admina
- Przeglądać aktywnych graczy, wyrzucać graczy (`Kick`), restartować mecz i podglądać dziennik zdarzeń

---

## 3. Uruchomienie w Dockerze
```bash
docker compose up -d --build
```
Pliki serwera (konfiguracja i wgrane mapy) zapisują się trwale w lokalnym katalogu `./server_data`.

### Automatyczna aktualizacja serwera z GitHuba
```bash
chmod +x update_server.sh
./update_server.sh
```
Skrypt pobiera najnowszą wersję z GitHuba (obsługuje zarówno `git pull`, jak i katalog wrzucony bez `.git`), zachowuje `./server_data` i przebudowuje/restartuje kontener Docker (lub natywną binarkę `giertka-server`).

### Komendy czatu w konsoli serwera
Po uruchomieniu serwera (lub podpięciu się przez `docker attach giertka-arena-server`) wpisanie tekstu i `Enter` wysyła komunikat na czat graczy jako `[SERWER]`. Dostępne też komendy: `say <tekst>`, `players`, `kick <id|nick>`, `map <plik.json>`, `help`.

### Zmienne środowiskowe
| Zmienna | Domyślnie | Opis |
|---|---|---|
| `GIERTKA_UDP_PORT` | `27960` | Port UDP rozgrywki |
| `GIERTKA_HTTP_PORT` | `27961` | Port panelu WWW / REST API |
| `GIERTKA_DATA_DIR` | `server_data` (`/data` w Dockerze) | Katalog konfiguracji i map |
| `GIERTKA_SEED_DIR` | `assets/levels` (`/app/seed_maps` w Dockerze) | Startowe mapy kopiowane przy pierwszym uruchomieniu |
| `GIERTKA_ADMIN_PASS` | *(puste)* | Opcjonalne hasło wymagane do akcji zapisu/wgrywania w panelu WWW |
