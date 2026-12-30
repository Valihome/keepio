# Keepio

**Keepio** este un utilitar cross-platform (Desktop & NAS/Docker), **100% local-first**, dedicat identificării și curățării în siguranță a dublurilor de fișiere și media, fără blocarea NAS-ului (**Zero-Freeze**) și fără ștergere directă (**Carantină atomică + Zero Suprascriere + Undo 1-Click**).

---

## Pornire Rapidă (Zero-Config Docker One-Liner)

Imaginea Multi-Arch (`linux/amd64` + `linux/arm64`) este publicată automat în GitHub Container Registry (GHCR). Înlocuiește `<owner>/<repo>` și căile locale, apoi rulează:

```bash
docker run -d \
  --name keepio \
  --restart unless-stopped \
  -p 8080:8080 \
  -e PUID=$(id -u) -e PGID=$(id -g) -e TZ=Europe/Bucharest \
  -v "$(pwd)/data:/data" \
  -v "/calea/catre/media:/mnt/media" \
  -v "/calea/catre/carantina:/mnt/quarantine" \
  ghcr.io/<owner>/<repo>:latest
```

Apoi deschide browser-ul la **`http://localhost:8080`** (sau `http://<IP-NAS>:8080`).

> **Tip pentru mutare atomică instantanee:** plasează folderul de carantină pe **același volum/filesystem** cu datele scanate (de ex. montează un volum părinte `-v "/volume1/media:/mnt/media"` și alege `/mnt/media/.keepio-quarantine` ca folder de carantină în aplicație).
> Pentru protecție suplimentară la nivel Docker pe o arhivă principală (*Sursă de Adevăr*), adaugă `-v "/calea/catre/arhiva:/mnt/archive:ro"`.

### Pornire cu Docker Compose
```bash
cp .env.example .env
# Editează căile și PUID/PGID din .env
docker compose up -d
```

---

## Funcționalități Cheie (MVP Faza 1)
- **Zero-Freeze:** profiluri `Silent` / `Balanced` / `Turbo` + `Pause / Resume / Cancel` cu progres live prin SSE.
- **Siguranță Absolută:** zero ștergere directă (`rm`), foldere **Sursă de Adevăr (Read-Only)**, mod **Dry-Run**, **Zero Suprascriere** (`_1`, `_2`, `_3` la orice coliziune) și **Undo / Restore 1-Click**.
- **Interfață Apple-Style:** design tokens semantici (`System`, `Light`, `Dark`, `Graphite`, `Warm Paper`), i18n (`RO` / `EN`), **Review Keyboard-First** (`↑`/`↓`, `Enter`, `I`), **Folder Picker**, **Impact Estimator live**, **Jurnal de Activitate** cu Auto-Pruning (`7 / 30 / 90 zile`) și **Meniu Help** cu Matricea de Combinații.

---

## Dezvoltare Locală
- **Backend Rust (`backend/`):**
  ```bash
  cd backend
  cargo run
  ```
- **Frontend React + Vite (`frontend/`):**
  ```bash
  cd frontend
  npm install
  npm run dev
  ```
  Accesibil la `http://localhost:5173` (cu proxy automat către `/api/v1` pe `127.0.0.1:8080`).

---

## Instalare Desktop (Windows)

1. Descarcă installer-ul **`Keepio_0.3.0_x64-setup.exe`** din [GitHub Releases](https://github.com/Valihome/keepio/releases).
2. Rulează installer-ul și pornește **Keepio** din Start Menu.
3. Folosește butonul **„Alege folder...”** pentru a selecta directorul local de scanat și acțiunea *Deschide în Explorer* pentru a localiza rapid fișierele.

> Baza de date SQLite (`keepio.db`) este salvată local în `%APPDATA%\Keepio`.

---

## Documentație
- [Specificație Produs](docs/00-PRODUCT-SPEC.md)
- [Arhitectură Tehnică](docs/01-ARCHITECTURE.md)
- [Schema SQLite & Contract API v1](docs/02-DATABASE-AND-API.md)
- [Interfața Web, Teme & Help](docs/03-UI-AND-HELP.md)
- [Ghid Deployment Docker (Generic, Synology, Portainer, Unraid, Multi-Arch)](docs/04-DEPLOYMENT-DOCKER.md)
- [Changelog](CHANGELOG.md)
