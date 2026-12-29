# Changelog

Toate modificările notabile ale proiectului **Keepio** sunt documentate în acest fișier.
Formatul respectă [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added
- Stabilirea numelui oficial al produsului: **Keepio**.
- Documentația inițială a produsului comercial (`docs/00-PRODUCT-SPEC.md`), incluzând analiza SWOT, strategia de poziționare, cerințele de UI Apple-style, sistemul de teme și meniul Help cu matrice de combinații.
- Specificația de arhitectură cross-platform (`docs/01-ARCHITECTURE.md`) pentru Desktop (Tauri) și NAS/Server (Docker Multi-Arch).
- Schema completă SQLite (`WAL`) și contractul API REST v1 (`docs/02-DATABASE-AND-API.md`).
- Regulile de auto-documentare și siguranță pentru dezvoltarea asistată de AI (`AGENTS.md`), inclusiv regula **Zero Suprascriere (Collision Handling)** (`_1`, `_2`, `_3` înainte de extensie cu persistența căii finale reale în `quarantine_log`).
- Fișier `.gitignore` pentru Rust (`backend/target/`), baze de date SQLite locale și fișiere temporare de OS/editor.
- Inițializarea backend-ului Rust MVP în `backend/` (`keepio-backend` v`0.1.0`) cu `axum`, `tokio`, `serde`, `rusqlite` (`bundled`) și `tracing` (exclusiv licențe comerciale compatibile MIT / Apache-2.0 / Public Domain).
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
    - *Meniu Help Complet* cu căutare instantanee, ghid pornire rapidă, dicționar complet de câmpuri/funcții (13 intrări), **Matricea de Combinații („Ce se întâmplă dacă...”)** și tooltip-uri contextuale (`?`) cu link direct către secțiunea Help relevantă.
  - Documentația `docs/03-UI-AND-HELP.md` și actualizarea `docs/01-ARCHITECTURE.md` conform regulii Docs-as-Code.
- **Folder Picker (Browse) Cross-Platform (Windows + Linux/Docker):**
  - Endpoint REST `GET /api/v1/fs/browse?path=<optional>` (`backend/src/api/fs_browse.rs`) care listează partițiile pe Windows (`C:\`, `D:\`, ...) sau `/` / `KEEPIO_BROWSE_ROOT` pe Linux/macOS/Docker, returnând exclusiv directoare sortate alfabetic cu `current_path` și `parent_path`, izolând erorile de permisiuni, acoperit cu teste unitare și de integrare.
  - Componenta modală Apple-style `FolderPickerModal` (`frontend/src/components/FolderPickerModal.tsx`) cu breadcrumb navigabil, buton **Up / Înapoi**, filtrare locală, suport complet pentru teme și i18n (`ro`/`en`), integrată cu buton **Browse** lângă fiecare folder de scanat și lângă `quarantine_dir` în `JobModal`.
  - Actualizarea contractului API în `docs/02-DATABASE-AND-API.md` și a documentației UI în `docs/03-UI-AND-HELP.md`.
- **Jurnal de Activitate (`activity_logs`) & Validare Vizibilă pe Formularul de Job:**
  - Migrare SQLite v2 (`add_activity_logs`) cu tabela `activity_logs` (`id`, `job_id`, `level`, `category`, `message`, `details`, `created_at`) și indexuri pe `created_at`, `level`, `job_id`.
  - Înregistrare automată de evenimente inteligibile pentru pornire/pauză/reluare/anulare/finalizare/eșec scanare, fișiere sărite (permisiuni/I/O/hashing, cu calea și eroarea exactă în `details`), mutări în carantină + coliziuni `_1, _2` rezolvate și restaurări 1-Click pe lot sau per fișier.
  - Endpoint-uri REST `GET /api/v1/logs` (paginat, filtre `level`, `job_id`, `category`, contoare `warn_count`/`error_count`) și `DELETE /api/v1/logs`, acoperite cu teste de integrare în `backend/tests/api_and_db.rs`.
  - Panou Apple-style **Jurnal de Activitate** (`frontend/src/views/ActivityLogView.tsx`) accesibil din sidebar/header (cu badge discret pentru erori/atenționări) și de pe cardul fiecărui job (**„Vezi jurnal”**), cu filtre rapide (*Toate*, *Doar Erori & Atenționări*, *Per Job*), secțiune expandabilă pentru `details`, **Refresh** și **Golește jurnalul**.
  - Validare vizibilă per câmp în `JobModal`: evidențiere roșie, mesaj sub fiecare câmp obligatoriu lipsă/invalid și scroll + focus automat până la primul câmp cu eroare.
  - Actualizarea `docs/02-DATABASE-AND-API.md` și `docs/03-UI-AND-HELP.md`.
- **Retenție automată (Auto-Pruning) pentru `activity_logs`:**
  - Adăugată cheia `log_retention_days` în `settings` (default `30`, validată în `PATCH /api/v1/settings`) și funcția `prune_activity_logs` (`backend/src/db/logs.rs`) care rulează automat la pornirea serverului (`main.rs`) și la finalul fiecărui job (`scanner/mod.rs`), ștergând intrările mai vechi de `log_retention_days` și păstrând maxim ultimele `10.000` de rânduri fără a atinge vreodată `quarantine_log`.
  - Expusă setarea `7 / 30 / 90 zile` în pagina **Setări** (`SettingsView.tsx`), actualizat dicționarul **Help** (`ro.json` / `en.json`) și acoperită cu test unitar + test de integrare API.
- **Pasul 4 — Împachetare Docker Universală (Multi-Arch `linux/amd64` & `linux/arm64`):**
  - Servire SPA statică din `KEEPIO_STATIC_DIR` cu `tower-http::services::ServeDir` (licență MIT) + fallback pe `index.html` fără a umbri rutele `/api/v1/*` (404 JSON garantat pe rute API inexistente) și fără a afecta dev-ul local Vite, acoperită cu test de integrare (`backend/tests/api_and_db.rs`).
  - Configurare unificată din variabile de mediu în `backend/src/main.rs` și `fs_browse.rs`: `KEEPIO_BIND_ADDR` (default `0.0.0.0:8080`), `KEEPIO_DB_PATH` (default `/data/keepio.db` pe Docker/Unix), `KEEPIO_BROWSE_ROOT` (default `/mnt` pe Docker/Linux) și `KEEPIO_STATIC_DIR`.
  - `Dockerfile` multi-stage (`node:22-alpine` → `rust:1-slim-bookworm` → `debian:bookworm-slim` cu `ca-certificates`, `curl`, `gosu`, `tzdata` și `HEALTHCHECK` pe `/api/v1/health`), `docker-entrypoint.sh` non-root (`PUID`/`PGID`), `.dockerignore`, `.gitattributes`, `docker-compose.yml` universal și `.env.example`.
  - Ghid complet de deployment Docker în `docs/04-DEPLOYMENT-DOCKER.md` (Docker generic, Synology Container Manager, Portainer, Unraid și `docker buildx` Multi-Arch) + actualizare `docs/01-ARCHITECTURE.md`.
  - Workflow GitHub Actions `.github/workflows/docker-publish.yml` pentru build & publicare automată Multi-Arch (`linux/amd64`, `linux/arm64`) în `ghcr.io/${{ github.repository }}:latest` (și tag-uri `v*`) folosind `GITHUB_TOKEN`, plus `README.md` și one-liner `docker run` gata de copy-paste în `README.md` și `docs/04-DEPLOYMENT-DOCKER.md`.

### Fixed
- Mutat `ARG RUST_IMAGE=rust:1-slim-bookworm` în global scope înainte de primul `FROM` în `Dockerfile` (rezolvă `UndefinedArgInFrom`) și adăugată curățarea `.fingerprint/keepio-backend*` + `touch src/main.rs src/lib.rs` pentru a garanta recompilarea binarului real peste cache-ul dependențelor Cargo.
- Eliminat loop-ul de refresh continuu din pagina **Jurnal de Activitate** (`ActivityLogView.tsx` + `App.tsx`) cauzat de callback-urile inline din `App.tsx` aflate în dependențele `fetchLogs`: toate callback-urile sunt acum stabilizate cu `useCallback` și `useRef`, `fetchLogs` depinde exclusiv de filtrele primitive `[page, levelFilter, jobFilter]`, cu protecție împotriva răspunsurilor stale.
