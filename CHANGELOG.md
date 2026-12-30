# Changelog

Toate modificările notabile ale proiectului **Keepio** sunt documentate în acest fișier.
Formatul respectă [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added
- **v0.3b — Finisaje Desktop Windows (Tauri v2 & Bundle NSIS) cu compatibilitate 100% Web/Docker:**
  - Adăugată comanda IPC nativă `reveal_in_explorer(path: String) -> Result<(), String>` în `src-tauri/src/lib.rs` (deschide Windows Explorer cu fișierul selectat via `explorer /select,<path>`, `open -R` pe macOS, `xdg-open` pe Linux) și expusă prin helper-ul dinamic `revealInExplorer` din `frontend/src/utils/tauri.ts`.
  - Adăugat buton discret cu iconiță folder („Deschide în Explorer”) lângă fiecare fișier din grupurile de duplicate în `frontend/src/views/ReviewView.tsx` (exclusiv când `'__TAURI_INTERNALS__' in window`; invizibil în modul Web/Docker), cu traduceri `ro`/`en`.
  - Consolidată oprirea curată a backend-ului embedded (`src-tauri/src/lib.rs` & `backend/src/lib.rs`): hook-uri pe `WindowEvent::CloseRequested` / `Destroyed` (fereastra `main`), `RunEvent::ExitRequested` / `Exit` și `Drop`, cu anularea automată a scanărilor active și a scheduler-ului fără procese rămase în fundal.
  - Configurat `src-tauri/tauri.conf.json` și `src-tauri/Cargo.toml` pentru release-ul Desktop `0.3.0`: `identifier: "ro.valihome.keepio"`, fereastră `Keepio` (`1280×800`, `minWidth: 960`, `minHeight: 640`, `center: true`) și bundle Windows NSIS (`bundle.active: true`, `bundle.targets: ["nsis"]`).
- **v0.3a — Fundație Desktop Nativă Tauri v2 (Windows) cu compatibilitate 100% Docker/NAS:**
  - Adăugat Cargo Workspace la rădăcină (`Cargo.toml` cu `members = ["backend", "src-tauri"]`) fără a modifica `backend/Cargo.toml` / `backend/Cargo.lock` și `backend/src/main.rs` pentru păstrarea compatibilității integrale cu build-ul Docker multi-stage.
  - Expusă funcția async publică `keepio_backend::start_embedded_server(data_dir: PathBuf)` în `backend/src/lib.rs` (inițializare SQLite WAL + `thumbnails/` în `data_dir`, auto-pruning `activity_logs`, background scheduler, binding Axum pe `127.0.0.1:0` cu returnarea portului alocat de OS) și permisă originea Windows WebView2 `http://tauri.localhost` în middleware-ul CORS; acoperită cu testul de integrare `backend/tests/embedded_server.rs`.
  - Inițializat proiectul Tauri v2 în `src-tauri/` (`Cargo.toml`, `build.rs`, `tauri.conf.json`, `capabilities/default.json`, `icons/`, `src/main.rs`, `src/lib.rs`): pornire automată a backend-ului embedded în `app.path().app_data_dir()` la `setup`, gestionare curată a shutdown-ului la `RunEvent::Exit`, comandă IPC `get_api_base_url() -> String` și plugin `tauri-plugin-dialog` cu permisiunile necesare pentru dialogul nativ de selecție foldere.
  - Adaptat frontend-ul React + Vite (`frontend/src/utils/tauri.ts`, `client.ts`, `App.tsx`, `JobModal.tsx`, `vite.config.ts`, `ro.json`/`en.json`): detecție automată `'__TAURI_INTERNALS__' in window`, inițializare dinamică a URL-ului API prin `get_api_base_url()`, buton **„Alege folder...”** cu `@tauri-apps/plugin-dialog` în modul Tauri și zero dependențe/modificări de comportament în modul Web/Docker.
  - Actualizate `.gitignore`, `.dockerignore` (exclude `src-tauri/`, `target/`, root `Cargo.toml`/`Cargo.lock`) și `docs/01-ARCHITECTURE.md`.

## [0.2.0] - 2026-12-29

### Added
- **v0.2a — Preview Vizual & Thumbnails în Review Duplicate (100% pure-Rust, zero dependențe C native):**
  - Adăugat crate-ul pure-Rust `image` (`jpeg`, `png`, `webp`, `gif`, `bmp`, licență MIT/Apache-2.0) în `backend/Cargo.toml` pentru build-uri Multi-Arch (`linux/amd64` & `linux/arm64`) rapide și curate.
  - Endpoint securizat `GET /api/v1/files/{id}/thumbnail?size=thumb|preview` (`backend/src/api/files.rs`): rezolvă calea fișierului strict după `id` din SQLite (Anti Path Traversal, `404` pe ID/fișier inexistent), rulează decodarea și redimensionarea (`thumb` max 256px, `preview` max 1280px, cu aplatizare alpha) în `tokio::task::spawn_blocking`, salvează cache determinist pe disc (`thumbnails/` lângă `KEEPIO_DB_PATH`) cu `Cache-Control: public, max-age=86400` și returnează curat `415 Unsupported Media Type` pe fișiere non-imagine sau corupte (fără `500`/panic).
  - Actualizat `Dockerfile` și `docker-entrypoint.sh` pentru pre-crearea `/data/thumbnails` cu permisiunile `PUID`/`PGID` (fără dependențe native adiționale).
  - Carduri vizuale cu thumbnails pătrate Apple-style (`FileThumbnail.tsx`: `loading="lazy"`, skeleton subtil, iconițe minimaliste per tip de fișier) și modal **Lightbox** (`ImageLightboxModal.tsx`: `?size=preview`, Dark/Light/teme via design tokens, închidere cu `Esc` / click exterior, nume fișier, cale completă, dimensiune și status *Păstrat / Sursă de Adevăr* sau *Propunere Carantină*) integrate în `ReviewView.tsx` cu traduceri `ro`/`en`.
  - Teste automate de integrare (`backend/tests/thumbnails.rs`) și actualizarea documentației (`docs/01-ARCHITECTURE.md`, `docs/02-DATABASE-AND-API.md`, `docs/03-UI-AND-HELP.md`).
- **v0.2b — Filtre Avansate per Job & Scanare Programată (Scheduler):**
  - Migrare SQLite v3 (`add_job_filters_and_schedule`) care extinde tabela `jobs` cu `include_extensions`, `exclude_extensions`, `min_file_size_bytes` (`DEFAULT 0`), `schedule_cron` (`daily` / `weekly` / `monthly` / `NULL`), `schedule_hour` (`DEFAULT 3`, `0..=23`) și `last_scheduled_run_at` (ISO 8601).
  - **Filtrare în Stage 1 (Walkdir):** `FileFilter` (`backend/src/scanner/mod.rs`) aplică `include_extensions`, `exclude_extensions` (case-insensitive, inclusiv fișiere `.ds_store` / `thumbs.db` și extensii compuse) și `min_file_size_bytes` încă din parcurgerea inițială, înainte de indexare în SQLite și hashing.
  - **Background Scheduler (`backend/src/scheduler/mod.rs`):** task `tokio::spawn` pornit în `main.rs` care verifică o dată pe minut pe ora locală dacă vreun job activ-programat corespunde cu `schedule_hour` și nu a rulat deja în fereastra sa (`daily` / `weekly` / `monthly`) și nici nu are deja un run activ; înregistrează pornirea în `activity_logs` cu categoria/sursa `scheduler` și actualizează `last_scheduled_run_at`.
  - Actualizarea endpoint-urilor `POST /api/v1/jobs` și `PUT` / `PATCH /api/v1/jobs/{id}` (plus CORS `PUT`) cu validare și normalizare automată a extensiilor (fără punct la început, lowercase, deduplicate) și a programării.
  - UI Apple-style minimalist în `JobModal.tsx` (secțiuni pliabile **Filtre Fișiere** cu preseturi 1-click *Toate*, *Doar Poze*, *Poze & Video*, *Documente*, extensii excluse și prag dimensiune minimă + **Programare Automată** *Manual* / *Zilnic* / *Săptămânal* / *Lunar* + selector oră) și badge discret pe cardul job-ului în `DashboardView.tsx` (ex: `Zilnic · 03:00`), plus actualizarea traducerilor `ro`/`en` și a meniului **Help**.
  - Teste automate unitare și de integrare (`backend/tests/filters_and_scheduler.rs`, `scanner/mod.rs`, `scheduler/mod.rs`).
- **v0.2c — Protecție Opțională cu Parolă (`KEEPIO_PASSWORD`) & Release `0.2.0`:**
  - Autentificare opțională bazată pe cookie `HttpOnly` (`keepio_session`, `SameSite=Lax; Path=/`, `TTL 7 zile`, cu `Secure` automat pe HTTPS / `X-Forwarded-Proto: https`) astfel încât și `<img src="/api/v1/files/:id/thumbnail">` funcționează nativ fără tokenuri în URL. Când `KEEPIO_PASSWORD` lipsește sau este goală, autentificarea este complet dezactivată.
  - Modul `backend/src/auth.rs` + endpoint-uri `GET /api/v1/auth/status`, `POST /api/v1/auth/login`, `POST /api/v1/auth/logout` și middleware `require_auth` pe toate rutele `/api/v1/*` (exceptând `/health` și `/auth/*`): comparare a parolei în timp constant (keyed BLAKE3 per proces), generare token aleatoriu de 32 octeți CSPRNG și rate-limiter în memorie per IP (`CF-Connecting-IP` / `X-Forwarded-For` / `X-Real-IP` / peer IP, max. 5 încercări eșuate/minut → `429 Too Many Requests` + `Retry-After`).
  - Ecran de autentificare Apple-style minimalist (`frontend/src/components/LoginScreen.tsx`) cu suport Dark/Light/teme și RO/EN, interceptare globală `401 Unauthorized` în `client.ts` / `App.tsx`, buton discret **Deconectare** când autentificarea este activă și intrare dedicată în **Meniul Help**.
  - Actualizarea `.env.example`, `docker-compose.yml` (`# KEEPIO_PASSWORD=` comentat implicit), `docs/01-ARCHITECTURE.md`, `docs/02-DATABASE-AND-API.md`, `docs/03-UI-AND-HELP.md`, `docs/04-DEPLOYMENT-DOCKER.md`, versiunea `0.2.0` în `backend/Cargo.toml` și `frontend/package.json`, și suita de teste de integrare `backend/tests/auth.rs`.

### Fixed
- Mutat `ARG RUST_IMAGE=rust:1-slim-bookworm` în global scope înainte de primul `FROM` în `Dockerfile` (rezolvă `UndefinedArgInFrom`) și adăugată curățarea `.fingerprint/keepio-backend*` + `touch src/main.rs src/lib.rs` pentru a garanta recompilarea binarului real peste cache-ul dependențelor Cargo.
- Eliminat loop-ul de refresh continuu din pagina **Jurnal de Activitate** (`ActivityLogView.tsx` + `App.tsx`) cauzat de callback-urile inline din `App.tsx` aflate în dependențele `fetchLogs`: toate callback-urile sunt acum stabilizate cu `useCallback` și `useRef`, `fetchLogs` depinde exclusiv de filtrele primitive `[page, levelFilter, jobFilter]`, cu protecție împotriva răspunsurilor stale.

## [0.1.0] - 2026-12-28

### Added
- Stabilirea numelui oficial al produsului: **Keepio**.
- Documentația inițială a produsului comercial (`docs/00-PRODUCT-SPEC.md`), incluzând analiza SWOT, strategia de poziționare, cerințele de UI Apple-style, sistemul de teme și meniul Help cu matrice de combinații.
- Specificația de arhitectură cross-platform (`docs/01-ARCHITECTURE.md`) pentru Desktop (Tauri) și NAS/Server (Docker Multi-Arch).
- Schema completă SQLite (`WAL`) și contractul API REST v1 (`docs/02-DATABASE-AND-API.md`).
- Regulile de auto-documentare și siguranță pentru dezvoltarea asistată de AI (`AGENTS.md`), inclusiv regula **Zero Suprascriere (Collision Handling)** (`_1`, `_2`, `_3` înainte de extensie cu persistența căii finale reale în `quarantine_log`).
- Fișier `.gitignore` pentru Rust (`backend/target/`), baze de date SQLite locale și fișiere temporare de OS/editor.
- Inițializarea backend-ului Rust MVP în `backend/` (`keepio-backend`) cu `axum`, `tokio`, `serde`, `rusqlite` (`bundled`) și `tracing` (exclusiv licențe comerciale compatibile MIT / Apache-2.0 / Public Domain).
- Configurare conexiune SQLite cu `PRAGMA journal_mode = WAL`, `synchronous = NORMAL`, `foreign_keys = ON`, `busy_timeout = 5000`, `temp_store = MEMORY` și runner de migrări inițiale pentru cele 9 tabele (`settings`, `jobs`, `job_folders`, `files`, `duplicate_groups`, `duplicate_items`, `ignored_pairs`, `quarantine_batches`, `quarantine_log`).
- Primele 3 endpoint-uri REST sub `/api/v1`: `GET /api/v1/health`, `GET /api/v1/settings` (default: `theme: "system"`, `language: "ro"`, `throttle_profile: "silent"`) și `PATCH /api/v1/settings` cu validare și persistență în SQLite.
- Helper-ul `resolve_unique_path(path)` (`backend/src/fs_safe.rs`) pentru regula **Zero Suprascriere** (`nume_1.ext`, `nume_2.ext`, `nume_3.ext`), acoperit cu 6 teste unitare.
- Suită de teste de integrare (`backend/tests/api_and_db.rs`) care verifică PRAGMA-urile SQLite, migrările, constrângerile `FOREIGN KEY` și endpoint-urile `/api/v1/health` și `/api/v1/settings`.
- **Pasul 2 (Faza 1 MVP) — Management Job-uri & Control Scanare:** Endpoint-urile `/api/v1/jobs` (`GET`, `POST`), `/api/v1/jobs/{id}` (`GET`, `PATCH`, `DELETE`), control asincron `start` / `pause` / `resume` / `cancel` și stream live SSE `GET /api/v1/jobs/{id}/events` (`event: scan_progress`).
- **Pipeline de Scanare Incrementală (Zero-Freeze) & Auto-Keep Engine (`backend/src/scanner/`):**
  - Worker asincron `tokio` cu limitare de concurență după `throttle_profile` (`silent` = 1 worker + pauze scurte I/O, `balanced` = 2 workeri, `turbo` = nuclee CPU disponibile).
  - Etapa 1 (Indexare & Diff): parcurgere cu excluderi automate OS (`@eaDir`, `#recycle`, `.@__thumb`, `.DS_Store`, `Thumbs.db`, `$RECYCLE.BIN`) + excluderea automată a `quarantine_dir`, comparare incrementală `(path, size, mtime)` și izolare erori I/O ca `status = 'error'`.
  - Etapa 2 (Hashing în 3 pași): grupare după `size > 0`, `partial_hash` cu `blake3` (primii 64KB + ultimii 64KB) și `full_hash` SHA-256 complet doar pentru candidații cu același `partial_hash`.
  - Etapa 3 (Auto-Keep): populare `duplicate_groups` și `duplicate_items` (respectând `ignored_pairs`) după ierarhia `is_read_only = 1` > `priority` mai mică > `mtime` mai vechi, garantând `KEEP` pentru toate fișierele din foldere Read-Only.
- **Review, Dry-Run & Carantină Atomică (Zero Ștergere Directă):**
  - Endpoint-uri pentru `GET /api/v1/jobs/{id}/groups` (paginat + sortare + filtrare status), `POST /api/v1/jobs/{id}/dry-run`, `POST /api/v1/groups/{group_id}/resolve` (cu protecție Read-Only), `POST /api/v1/groups/{group_id}/ignore`, `POST /api/v1/jobs/{id}/apply-auto-keep`, `GET /api/v1/quarantine/batches`, `GET /api/v1/quarantine/batches/{batch_id}`, `POST /api/v1/quarantine/batches/{batch_id}/restore` și `POST /api/v1/quarantine/items/{log_id}/restore`.
  - Utilitarul `move_file_safe` (`backend/src/fs_safe.rs`) care aplică `resolve_unique_path` (`_1`, `_2`, `_3`) la orice mutare/restaurare, folosește `rename` atomic pe același disc și fallback copy + verificare SHA-256 + remove cross-device.
- **Teste automate end-to-end (`backend/tests/scan_and_quarantine.rs`):** Acoperire completă pentru scanare incrementală, excluderi OS, foldere Read-Only, Dry-Run, coliziuni `_1` atât în carantină cât și la Restore 1-Click, `ignore`/`resolve`, izolare erori și `pause`/`resume`/`cancel`.
- **Pasul 3 — Interfața Web Apple-Style (`frontend/`) & Integrare Backend:**
  - Inițializarea proiectului **React + TypeScript + Vite + Tailwind CSS v4** în `frontend/` cu proxy Vite `/api` → backend Rust (suport SSE fără timeout) și middleware CORS nativ în Axum (`backend/src/lib.rs`) pentru dezvoltare locală.
  - **Design System & Teme Extensibile (`frontend/src/styles/tokens.css`, `extra-themes.css`, `ThemeProvider.tsx`):** Estetică Apple-style cu sidebar/header translucid (`backdrop-blur`), exclusiv variabile CSS semantice (`--bg-canvas`, `--bg-surface`, `--bg-elevated`, `--text-primary`, `--text-secondary`, `--border-subtle`, `--accent-primary`), mod implicit `system` sincronizat cu OS-ul, `light`, `dark` și teme extensibile (`graphite`, `warm-paper`).
  - **Internaționalizare completă (`frontend/src/i18n/`):** Fișiere JSON separate pentru Română (`ro.json`) și Engleză (`en.json`), detectare automată a limbii browserului și sincronizare bidirecțională cu `GET/PATCH /api/v1/settings`.
  - **Ecrane principale conectate la `/api/v1`:**
    - *Dashboard & Jobs* cu formular creare/editare job (foldere cu prioritate și bifă **Sursă de Adevăr / Read-Only**, folder carantină, profil `Silent` / `Balanced` / `Turbo`) și **Impact Estimator live** (Viteză, Încărcare NAS/CPU, Siguranță + explicații dinamice).
    - *Scanare Live* conectat la SSE (`GET /api/v1/jobs/{id}/events`), progres per etapă, contoare fișiere/erori izolate și controale **Start / Pause / Resume / Cancel**.
    - *Review Duplicate* paginat și **Keyboard-First** (`↑`/`↓` navigare, `Enter` Resolve, `I` Ignore Pair), modal **Dry-Run** cu garanția **0 fișiere din Read-Only atinse**, **Apply Auto-Keep**, **Resolve** și **Ignore Pair**.
    - *Carantină & Undo 1-Click* cu listă loturi, detalii fișiere (evidențiere Zero Suprascriere `_1, _2, _3`) și **Restore 1-Click** pe întreg lotul sau pe un singur fișier.
    - *Meniu Help Complet* cu căutare instantanee, ghid pornire rapidă, dicționar complet de câmpuri/funcții, **Matricea de Combinații („Ce se întâmplă dacă...”)** și tooltip-uri contextuale (`?`) cu link direct către secțiunea Help relevantă.
  - Documentația `docs/03-UI-AND-HELP.md` și actualizarea `docs/01-ARCHITECTURE.md` conform regulii Docs-as-Code.
- **Folder Picker (Browse) Cross-Platform (Windows + Linux/Docker):**
  - Endpoint REST `GET /api/v1/fs/browse?path=<optional>` (`backend/src/api/fs_browse.rs`) care listează partițiile pe Windows (`C:\`, `D:\`, ...) sau `/` / `KEEPIO_BROWSE_ROOT` pe Linux/macOS/Docker, returnând exclusiv directoare sortate alfabetic cu `current_path` și `parent_path`, izolând erorile de permisiuni, acoperit cu teste unitare și de integrare.
  - Componenta modală Apple-style `FolderPickerModal` (`frontend/src/components/FolderPickerModal.tsx`) cu breadcrumb navigabil, buton **Up / Înapoi**, filtrare locală, suport complet pentru teme și i18n (`ro`/`en`), integrată cu buton **Browse** lângă fiecare folder de scanat și lângă `quarantine_dir` în `JobModal`.
- **Jurnal de Activitate (`activity_logs`) & Validare Vizibilă pe Formularul de Job:**
  - Migrare SQLite v2 (`add_activity_logs`) cu tabela `activity_logs` (`id`, `job_id`, `level`, `category`, `message`, `details`, `created_at`) și indexuri pe `created_at`, `level`, `job_id`.
  - Înregistrare automată de evenimente inteligibile pentru pornire/pauză/reluare/anulare/finalizare/eșec scanare, fișiere sărite (permisiuni/I/O/hashing, cu calea și eroarea exactă în `details`), mutări în carantină + coliziuni `_1, _2` rezolvate și restaurări 1-Click pe lot sau per fișier.
  - Endpoint-uri REST `GET /api/v1/logs` și `DELETE /api/v1/logs`, panou Apple-style **Jurnal de Activitate** (`ActivityLogView.tsx`) și validare vizibilă per câmp în `JobModal`.
- **Retenție automată (Auto-Pruning) pentru `activity_logs`:**
  - Adăugată cheia `log_retention_days` în `settings` (default `30`, validată în `PATCH /api/v1/settings`, opțiuni UI `7 / 30 / 90 zile`) și funcția `prune_activity_logs` (`backend/src/db/logs.rs`) care rulează automat la pornirea serverului și la finalul fiecărui job fără a atinge `quarantine_log`.
- **Pasul 4 — Împachetare Docker Universală (Multi-Arch `linux/amd64` & `linux/arm64`):**
  - Servire SPA statică din `KEEPIO_STATIC_DIR` cu `tower-http::services::ServeDir` + fallback `index.html`, configurare unificată din variabile de mediu (`KEEPIO_BIND_ADDR`, `KEEPIO_DB_PATH`, `KEEPIO_BROWSE_ROOT`, `KEEPIO_STATIC_DIR`), `Dockerfile` multi-stage, `docker-entrypoint.sh` non-root (`PUID`/`PGID`), `docker-compose.yml`, `.env.example`, ghid complet `docs/04-DEPLOYMENT-DOCKER.md`, `README.md` și workflow CI/CD `.github/workflows/docker-publish.yml` pentru GHCR Multi-Arch.
