# Keepio — Arhitectură Tehnică (v1.1)

## 1. Principiul „Write Once, Ship Everywhere”
Aplicația este separată într-un **Core Engine nativ** (un singur binar compilat, zero dependențe de runtime) și o **interfață Web modernă**, împachetate în două distribuții:

| Strat | Tehnologie | Rol |
| :--- | :--- | :--- |
| **Core Engine** | **Rust** (Axum + Tokio) | Scanare, hashing, Auto-Throttling, reguli Auto-Keep, API HTTP local |
| **Persistență** | **SQLite** (embedded, mod `WAL`) | Index incremental, cache hash-uri, grupuri duplicate, jurnal carantină, Ignore Pairs |
| **Frontend UI** | **React / Svelte + Tailwind CSS** | UI Apple-style, Design Tokens (Teme), Help interactiv, Side-by-Side review |
| **Ediția Desktop** | **Tauri** | Installer nativ (~15–25 MB) pentru Windows (NSIS `.exe`), macOS (`.dmg`), Linux (`.AppImage`/`.deb`) |
| **Ediția NAS / Server** | **Docker Multi-Arch** (`linux/amd64`, `linux/arm64`) | Container ușor pentru Synology, QNAP, TrueNAS, Unraid, CasaOS, Raspberry Pi |

---

## 2. Arhitectura UI: Design System, Teme & Help Interactiv

### A. Sistem de Teme (CSS Design Tokens)
* Toate culorile de fundal, suprafețe translucide, borduri, text și accente sunt definite prin variabile CSS semantice (`--bg-canvas`, `--bg-surface`, `--text-primary`, `--accent-primary`, `--border-subtle`) sub atributul `data-theme="light | dark | ..."`.
* **Default:** `system` (ascultă `prefers-color-scheme`), cu override manual pentru `light` și `dark`.
* Adăugarea unei teme noi de culoare necesită doar un fișier CSS nou cu valorile token-urilor, fără modificări în componentele UI.

### B. Sistemul de Help & Impact Estimator
* Conținutul meniului Help este stocat structurat (JSON/Markdown i18n în `ro` și `en`) pe 3 secțiuni:
  1. **Ghid de pornire rapidă**
  2. **Referință completă a câmpurilor și funcțiilor** (căutabilă instant)
  3. **Matricea de Combinații** (explică interacțiunea dintre *Profil Performanță*, *Tip Scanare*, *Prag Similaritate*, *EXIF Merge* și *Read-Only*)
* În pagina de configurare a unui Job, un **Impact Estimator** determinist calculează în timp real și afișează pe 3 bare simple: **Viteză estimată**, **Încărcare NAS/CPU** și **Nivel de Siguranță**, explicând de ce s-a modificat scorul la fiecare bifă sau slider.

---

## 3. Arhitectura Zero-Freeze (Hardware-Aware Auto-Throttling)
Pentru a preveni blocarea NAS-ului sau a stației de lucru:
* **Detecție automată:** Core Engine detectează numărul de nuclee și mediul (container vs. desktop).
* **Priorități native OS:**
  * Linux / Docker: `nice -n 19` și `ionice -c 3` (Idle I/O).
  * Windows: `EcoQoS` / Background I/O priority.
  * macOS: `QoS Background`.
* **Control din UI:** 3 profiluri predefinite (**Silent**, **Balanced**, **Turbo**) + butoane **Pause / Resume** persistente.
* **Consum minim de RAM:** Rezultatele și thumbnail-urile sunt servite paginat din SQLite și cache pe disc, niciodată încărcate integral în memorie.

---

## 4. Pipeline-ul de Scanare (4 Etape Progresive)

1. **Indexare & Diff (Incremental):**
   * Parcurge directoarele ignorând automat excluderile de OS (`@eaDir`, `#recycle`, `.@__thumb`, `.DS_Store`, `Thumbs.db`, `$RECYCLE.BIN`) și aplicând filtrele per job (`include_extensions`, `exclude_extensions` case-insensitive și `min_file_size_bytes`) încă din parcurgerea Walkdir, înainte de indexare și hashing.
   * Compară `(path, size, mtime)` cu SQLite; fișierele nemodificate sunt sărite instant.
2. **Filtru Rapid pentru Duplicate Exacte:**
   * Grupează fișierele cu `size` identic.
   * Calculează **Partial Hash** (primii 64 KB + ultimii 64 KB cu `xxHash`/`blake3`).
   * Calculează **Full SHA-256** doar pentru candidații care trec de hash-ul parțial.
3. **Amprentare Media (Faza 2 — opțională per Job):**
   * **Poze:** `pHash` + rezoluție + scor EXIF + scor claritate (Blur Detection).
   * **Video:** `ffprobe` + 3–5 cadre cheie (`10%`, `30%`, `50%`, `70%`, `90%`).
   * **Muzică:** `fpcalc` (Chromaprint) + codec/bitrate/tag-uri.
4. **Grupare & Auto-Keep Engine:**
   * Aplică prioritatea folderelor (Read-Only Reference > Arhivă > Incoming).
   * Aplică regulile deterministe per tip de fișier și marchează recomandarea `KEEP` / `QUARANTINE`.

---

## 5. Protocolul de Siguranță & Carantină
* **Zero Ștergere Directă:** În fluxul de curățare nu se apelează `rm` / `unlink` / `remove_file` pe fișierele utilizatorului; totul se mută controlat în carantină.
* **Mutare Atomică:** Carantina este plasată pe același volum/filesystem cu datele (acolo unde este posibil), astfel încât mutarea să fie instantanee (`rename` atomic), fără copiere fizică.
* **Zero Suprascriere (Collision Handling):** La orice mutare (către carantină sau la Restore), dacă fișierul destinație există deja, nu se suprascrie niciodată. Helper-ul `resolve_unique_path(path)` adaugă automat un sufix numeric incremental înainte de extensie (`nume_1.ext`, `nume_2.ext`, `nume_3.ext`), iar calea finală reală rezultată se persistă în `quarantine_log`.
* **Structură păstrată:** `/quarantine/<batch_id>/<calea_relativa_originala>`.
* **Audit & Undo:** Fiecare mutare este salvată în tabela `quarantine_log`. Restaurarea (pe fișier sau pe întreg lotul) aplică aceeași regulă Zero Suprascriere și mută fișierul înapoi fără riscul de a suprascrie date noi apărute între timp.

---

## 6. Structura Backend Rust (`backend/`)
* `src/main.rs` — inițializare `tracing`, configurare din variabile de mediu (`KEEPIO_BIND_ADDR`, `KEEPIO_DB_PATH`, `KEEPIO_BROWSE_ROOT`, `KEEPIO_STATIC_DIR`, `KEEPIO_PASSWORD`), SQLite WAL, migrări, Auto-Pruning la pornire, pornire background scheduler și server HTTP Axum (cu `ConnectInfo<SocketAddr>`).
* `src/lib.rs` — asamblare `AppState` (inclusiv `ScanManager` și `AuthManager`), router `/api/v1`, funcția publică `start_embedded_server(data_dir)` pentru pornirea backend-ului embedded pe `127.0.0.1:0` (SQLite + `thumbnails/` + background scheduler), servire statică SPA prin `tower-http::services::ServeDir` (cu fallback pe `index.html` când `KEEPIO_STATIC_DIR` este setat) și middleware CORS pentru originile locale de dezvoltare și Tauri (`localhost` / `127.0.0.1` / `tauri://localhost` / `http://tauri.localhost` / `https://tauri.localhost`).
* `src/auth.rs` — protecție opțională bazată pe `KEEPIO_PASSWORD`: comparare în timp constant cu BLAKE3 keyed hash per proces, session store în memorie (token 32 bytes CSPRNG, TTL 7 zile), cookie `HttpOnly; SameSite=Lax` (+ `Secure` pe HTTPS/`X-Forwarded-Proto: https`) și rate-limiter per IP (5 încercări eșuate/minut → `429`).
* `src/db/` — deschidere conexiune SQLite cu `PRAGMA` obligatorii (`WAL`, `NORMAL`, `foreign_keys`, `busy_timeout = 5000`), migrări inițiale și repozitorii pentru setări, `jobs`/`job_folders`, `files`/`duplicate_groups`/`ignored_pairs` și `quarantine_batches`/`quarantine_log`.
* `src/scanner/` — `ScanManager` (control concurență `silent`/`balanced`/`turbo`, Pause/Resume/Cancel, broadcast SSE), pipeline incremental în 3 etape (Indexare & Diff cu excluderi OS + filtre per job `FileFilter` -> `blake3` parțial 64KB+64KB -> `SHA-256` complet) și motorul determinist **Auto-Keep**.
* `src/scheduler/` — background scheduler ușor `tokio::spawn` (verificare o dată pe minut pe ora locală SQLite `'localtime'`) care pornește automat job-urile programate (`daily` / `weekly` / `monthly`) la `schedule_hour` fără porniri duble în aceeași fereastră și fără suprapunere cu run-uri active, logând sursa `scheduler` în `activity_logs` și actualizând `last_scheduled_run_at`.
* `src/api/` — handlere REST pentru `/health`, `/auth` (`/status`, `/login`, `/logout` + middleware `require_auth`), `/settings`, `/fs/browse`, `/logs`, `/files/{id}/thumbnail` (pure-Rust `image` + cache pe disc în `thumbnails/` lângă `KEEPIO_DB_PATH`), `/jobs` (+ control scanare & SSE `/events`), `/groups` (+ `/dry-run`, `/resolve`, `/ignore`, `/apply-auto-keep`) și `/quarantine` (+ Restore 1-Click pe lot sau per fișier).
* `src/fs_safe.rs` — utilitare sigure pentru filesystem: `resolve_unique_path(path)` (Zero Suprascriere `_1`, `_2`, `_3`), `move_file_safe` (`rename` atomic pe același disc sau copy + verificare SHA-256 + remove cross-device), excluderi OS și funcții de hashing streaming.

---

## 7. Structura Frontend Web (`frontend/`)
* Stack: **React 19 + TypeScript + Vite + Tailwind CSS v4** cu proxy `/api` → backend Rust (`127.0.0.1:8080`, `timeout: 0` pentru SSE).
* `src/styles/tokens.css` & `src/styles/themes/extra-themes.css` — Design Tokens semantici pentru `light`, `dark`, `system` și teme suplimentare extensibile (`graphite`, `warm-paper`).
* `src/i18n/` — traduceri JSON separate (`ro.json`, `en.json`), detectare automată din browser și sincronizare cu `GET/PATCH /api/v1/settings`.
* `src/views/` — ecranele conectate la `/api/v1`: Dashboard & Jobs (cu **Impact Estimator live**), Scanare Live (SSE + Pause/Resume/Cancel), Review Duplicate (paginat, thumbnails + Lightbox preview, **Keyboard-First** `↑`/`↓`/`Enter`/`I`, Dry-Run, Apply Auto-Keep), Carantină & Undo 1-Click, Jurnal de Activitate, Meniu Help complet (căutare instantanee, dicționar, Matricea de Combinații) și Setări.
* `src/utils/tauri.ts` & `src/api/client.ts` — detectare automată a mediului Tauri (`'__TAURI_INTERNALS__' in window`) cu importuri dinamice pentru `@tauri-apps/api/core` (`get_api_base_url`, `reveal_in_explorer`) și `@tauri-apps/plugin-dialog` (dialog nativ Windows „Alege folder...” în `JobModal.tsx` și buton discret „Deschide în Explorer” per fișier în `ReviewView.tsx`); în modul Web/Docker rămâne 100% compatibil cu URL relativ `/api/v1` și fără dependențe Tauri încărcate.
* Detalii complete despre sistemul de teme și Help în `docs/03-UI-AND-HELP.md`.

---

## 8. Împachetare Docker Multi-Arch (`Dockerfile` & `docker-compose.yml`)
* `Dockerfile` multi-stage (`node:22-alpine` → `rust:1-slim-bookworm` → `debian:bookworm-slim`) compatibil `linux/amd64` și `linux/arm64`, cu `HEALTHCHECK` pe `/api/v1/health`.
* `docker-entrypoint.sh` non-root cu `PUID`/`PGID` via `gosu` (ajustează permisiunile exclusiv pe `/data`, fără a atinge `/mnt`).
* `docker-compose.yml` universal + `.env.example` și ghid complet de deployment în `docs/04-DEPLOYMENT-DOCKER.md`.
* `backend/Cargo.toml` + `backend/Cargo.lock` rămân compilabile standalone (`cargo build --release --locked`), iar `.dockerignore` exclude `src-tauri/` și fișierele workspace root pentru compatibilitate Docker 100%.

---

## 9. Ediția Desktop Nativă — Tauri v2 (`src-tauri/` & Cargo Workspace)
* **Cargo Workspace (`Cargo.toml`):** include `backend` (`keepio-backend`) și `src-tauri` (`keepio-desktop`) cu `resolver = "2"`, fără workspace inheritance în `backend/Cargo.toml` pentru a păstra build-ul Docker standalone neafectat.
* **Backend Embedded (`start_embedded_server`):** la pornirea aplicației Desktop (`setup` din `src-tauri/src/lib.rs`), Tauri rezolvă `app.path().app_data_dir()`, pornește serverul Axum embedded pe `127.0.0.1:0` (port liber ales de OS, SQLite WAL + cache `thumbnails/` + background scheduler), salvează portul în Tauri State (`EmbeddedBackendState`) și îl expune frontend-ului prin comanda IPC `get_api_base_url() -> String`.
* **Dialog Nativ OS & Explorer:** plugin-ul `tauri-plugin-dialog` cu permisiunile `core:default`, `dialog:default` și `dialog:allow-open` în `src-tauri/capabilities/default.json` permite selectarea nativă de foldere din `JobModal.tsx`, iar comanda IPC `reveal_in_explorer(path)` deschide managerul nativ de fișiere cu elementul selectat (`explorer /select,<path>` pe Windows, `open -R` pe macOS, `xdg-open` pe Linux).
* **Fereastră, Curățare & Bundle Windows NSIS (`src-tauri/tauri.conf.json`):** versiunea `0.3.0`, `identifier: "ro.valihome.keepio"`, fereastră `Keepio` (`1280×800`, min `960×640`, centrată), oprire curată a backend-ului embedded (server Axum, scheduler și scanări active) la `WindowEvent::CloseRequested` / `Destroyed` și `RunEvent::ExitRequested` / `Exit`, și împachetare Windows NSIS (`bundle.targets: ["nsis"]`, installer `.exe` fără WiX).
