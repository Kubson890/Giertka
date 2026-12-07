#!/usr/bin/env bash
set -euo pipefail

# Automatyczna aktualizacja serwera Giertka Arena z GitHuba.
# Obsługuje zarówno repozytorium Git, jak i katalog wrzucony ręcznie (SFTP/Docker).
# Nigdy nie nadpisuje ./server_data ani .env.

REPO="${GIERTKA_GITHUB_REPO:-Kubson890/Giertka}"
BRANCH="${GIERTKA_GITHUB_BRANCH:-master}"
TOKEN="${GIERTKA_GITHUB_TOKEN:-}"
MODE="auto"
RESTART=1

while [ "$#" -gt 0 ]; do
    case "$1" in
        --docker) MODE="docker"; shift ;;
        --native) MODE="native"; shift ;;
        --branch) BRANCH="${2:-main}"; shift 2 ;;
        --repo) REPO="${2:-Kubson890/Giertka}"; shift 2 ;;
        --no-restart) RESTART=0; shift ;;
        -h|--help)
            cat << 'EOF'
Użycie: ./update_server.sh [opcje]
  --docker       Wymuś przebudowanie i restart przez Docker Compose
  --native       Wymuś kompilację natywnej binarki Cargo (--bin giertka-server)
  --branch NAZWA Gałąź GitHub (domyślnie: master)
  --repo W/R     Repozytorium GitHub (domyślnie: Kubson890/Giertka)
  --no-restart   Pobierz pliki bez przebudowy/restartu
Zmienne środowiskowe:
  GIERTKA_GITHUB_TOKEN  Opcjonalny token PAT, jeśli repo na GitHubie jest prywatne
EOF
            exit 0
            ;;
        *)
            echo "Nieznana opcja: $1 (użyj --help)" >&2
            exit 1
            ;;
    esac
done

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

echo "==> Aktualizacja serwera Giertka z github.com/${REPO} (gałąź: ${BRANCH})..."

if [ -d "$ROOT_DIR/.git" ] && command -v git >/dev/null 2>&1; then
    echo "==> Wykryto repozytorium Git — pobieranie zmian (git pull)..."
    git fetch origin "$BRANCH"
    git pull --ff-only origin "$BRANCH"
else
    echo "==> Brak katalogu .git — pobieranie archiwum z GitHuba..."
    TAR_URL="https://github.com/${REPO}/archive/refs/heads/${BRANCH}.tar.gz"
    TMP_DIR="$(mktemp -d)"
    trap 'rm -rf "$TMP_DIR"' EXIT
    TAR_FILE="$TMP_DIR/repo.tar.gz"

    if command -v curl >/dev/null 2>&1; then
        CURL_ARGS=(-fsSL --retry 3)
        if [ -n "$TOKEN" ]; then
            CURL_ARGS+=(-H "Authorization: Bearer ${TOKEN}")
        fi
        if ! curl "${CURL_ARGS[@]}" "$TAR_URL" -o "$TAR_FILE"; then
            echo "BŁĄD: Nie udało się pobrać $TAR_URL" >&2
            echo "Sprawdź nazwę gałęzi (--branch master/main) albo ustaw GIERTKA_GITHUB_TOKEN jeśli repo jest prywatne." >&2
            exit 1
        fi
    elif command -v wget >/dev/null 2>&1; then
        WGET_ARGS=(-q -O "$TAR_FILE")
        if [ -n "$TOKEN" ]; then
            WGET_ARGS+=(--header="Authorization: Bearer ${TOKEN}")
        fi
        if ! wget "${WGET_ARGS[@]}" "$TAR_URL"; then
            echo "BŁĄD: Nie udało się pobrać $TAR_URL" >&2
            echo "Sprawdź nazwę gałęzi (--branch master/main) albo ustaw GIERTKA_GITHUB_TOKEN jeśli repo jest prywatne." >&2
            exit 1
        fi
    else
        echo "BŁĄD: Wymagany jest 'curl', 'wget' lub 'git' do pobrania aktualizacji." >&2
        exit 1
    fi

    tar -xzf "$TAR_FILE" -C "$TMP_DIR"
    SRC_ROOT="$(find "$TMP_DIR" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
    if [ -z "$SRC_ROOT" ] || [ ! -f "$SRC_ROOT/Cargo.toml" ]; then
        echo "BŁĄD: Pobrane archiwum nie zawiera poprawnego projektu Giertka." >&2
        exit 1
    fi

    # Kopia zapasowa config.json przed aktualizacją
    if [ -f "$ROOT_DIR/server_data/config.json" ]; then
        cp -f "$ROOT_DIR/server_data/config.json" "$ROOT_DIR/server_data/config.json.bak"
    fi

    # Bezpieczna podmiana kodu źródłowego (czyste src/ zapobiega starym osieroconym plikom)
    rm -rf "$ROOT_DIR/src"
    cp -a "$SRC_ROOT/src" "$ROOT_DIR/src"
    for f in Cargo.toml Cargo.lock Dockerfile docker-compose.yml .dockerignore SERVER.md update_server.sh; do
        if [ -f "$SRC_ROOT/$f" ]; then
            cp -a "$SRC_ROOT/$f" "$ROOT_DIR/$f"
        fi
    done
    if [ -d "$SRC_ROOT/assets/levels" ]; then
        mkdir -p "$ROOT_DIR/assets/levels"
        cp -a "$SRC_ROOT/assets/levels/." "$ROOT_DIR/assets/levels/"
    fi
    chmod +x "$ROOT_DIR/update_server.sh"
fi

NEW_VER="$(awk -F '"' '/^version = / { print $2; exit }' "$ROOT_DIR/Cargo.toml" || echo "?")"
echo "==> Pliki zaktualizowane do wersji v${NEW_VER}."

if [ "$RESTART" -eq 0 ]; then
    echo "==> Pominięto restart (--no-restart)."
    exit 0
fi

if [ "$MODE" = "auto" ]; then
    if [ -f "$ROOT_DIR/docker-compose.yml" ] && command -v docker >/dev/null 2>&1; then
        MODE="docker"
    else
        MODE="native"
    fi
fi

if [ "$MODE" = "docker" ]; then
    echo "==> Przebudowywanie i uruchamianie kontenera Docker..."
    if docker compose version >/dev/null 2>&1; then
        docker compose up -d --build
    elif command -v docker-compose >/dev/null 2>&1; then
        docker-compose up -d --build
    else
        echo "BŁĄD: Nie znaleziono 'docker compose' ani 'docker-compose'." >&2
        exit 1
    fi
    echo "==> Serwer Docker zaktualizowany i uruchomiony (v${NEW_VER})."
elif [ "$MODE" = "native" ]; then
    if ! command -v cargo >/dev/null 2>&1; then
        echo "BŁĄD: Nie znaleziono 'cargo' do kompilacji natywnej binarki." >&2
        exit 1
    fi
    echo "==> Kompilacja giertka-server (release)..."
    cargo build --release --no-default-features --bin giertka-server
    if command -v systemctl >/dev/null 2>&1 && systemctl list-unit-files giertka-server.service >/dev/null 2>&1; then
        echo "==> Restartowanie usługi systemd giertka-server..."
        systemctl restart giertka-server || sudo systemctl restart giertka-server
    else
        echo "==> Gotowe! Binarka: $ROOT_DIR/target/release/giertka-server (v${NEW_VER})"
        echo "    Jeśli serwer działał w screen/tmux/tle, uruchom go ponownie."
    fi
fi
