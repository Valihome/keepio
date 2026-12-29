# Reguli de Dezvoltare și Documentare — Keepio

Acest fișier definește regulile obligatorii pentru orice agent AI (Antigravity) și dezvoltator care lucrează la proiectul **Keepio**.

## 1. Regula de Aur: Docs-as-Code
Niciun task, feature sau refactoring nu este considerat finalizat până când documentația aferentă nu este actualizată.

* **Modificări de produs / roadmap / reguli comerciale** -> actualizează `docs/00-PRODUCT-SPEC.md`.
* **Modificări de arhitectură, stack, UI/Teme sau flux de procesare** -> actualizează `docs/01-ARCHITECTURE.md`.
* **Modificări în schema SQLite sau endpoint-uri API** -> actualizează `docs/02-DATABASE-AND-API.md`.
* **Modificări ale algoritmilor de hashing, Auto-Keep sau excluderi** -> actualizează `docs/03-DEDUP-ENGINE-RULES.md`.
* **Modificări de setări / opțiuni în UI** -> actualizează obligatoriu și **Meniul Help din aplicație** (descrierea câmpului + efectul combinațiilor cu alte setări).
* **Decizii tehnice majore** -> creează un fișier nou în `docs/adr/NNN-titlu-scurt.md` (format: Context, Decizie, Consecințe).
* **Jurnal obligatoriu:** La finalul fiecărui task, adaugă o intrare concisă sub `[Unreleased]` în `CHANGELOG.md`.

## 2. Reguli Stricte de Siguranță & Calitate (Non-Negociabile)
1. **Docs-as-Code:** Niciun task nu este finalizat până nu sunt actualizate fișierele relevante din `/docs` și `CHANGELOG.md`.
2. **Zero Ștergere Directă:** Nucleul de deduplicare NU are voie să apeleze `rm` / `unlink` / `remove_file` pe fișierele utilizatorului în fluxul de curățare. Toate acțiunile mută fișierele în folderul de carantină cu înregistrare în SQLite.
3. **Zero Suprascriere (Collision Handling):** La orice mutare (către carantină sau la Restore), dacă fișierul destinație există deja, nu se suprascrie niciodată — se adaugă sufix numeric incremental înainte de extensie (`nume_1.ext`, `nume_2.ext`, `nume_3.ext`), iar calea finală reală se salvează în `quarantine_log`.
4. **Izolarea Erorilor:** Orice operație de I/O, decodare imagine/video, citire EXIF sau fișier fără permisiuni trebuie izolată per fișier. Un fișier corupt sau inaccesibil se loghează ca `skipped/error` și nu oprește scanarea.
5. **Zero-Freeze:** Operațiile de scanare și hashing trebuie să respecte limitele de CPU/I/O configurate prin profilurile `silent`, `balanced` și `turbo`, cu prioritate redusă la nivel de OS.
6. **Licențe Comerciale:** Nu introduce dependențe cu licență GPL/AGPL în codul compilat (inclusiv build-uri FFmpeg GPL). Folosește exclusiv MIT, Apache 2.0, BSD sau LGPL.
7. **Design System:** Toate componentele UI folosesc exclusiv variabile CSS semantice (design tokens) pentru a suporta nativ Light, Dark, System și teme suplimentare de culoare.
