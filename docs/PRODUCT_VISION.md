# GRAVITY — Product Vision

**Tagline**: *Every gigabyte has a story.*

## The Problem

Almost every Windows 10 and Windows 11 owner eventually hits the same quiet frustration: free space on `C:` keeps shrinking week after week, and standard tools cannot explain **why**.

- **Windows File Explorer ("This PC")** shows how little space remains right now, not what consumed 18 GB since Tuesday.
- **Traditional treemap scanners** show what is currently huge (like an 80 GB game you intentionally installed last year), drowning out the 14 GB hidden cache or runaway log directory that actually grew overnight.
- **Opaque "PC cleaner" utilities** push aggressive subscriptions, telemetry, and risky registry/file deletions without giving clear, trustworthy evidence.

## The Solution

**GRAVITY — Intelligent Storage Detective** is a local-first, privacy-respecting Windows desktop application built to measure, track, and explain storage changes over time.

Instead of merely listing big folders, GRAVITY answers the investigative questions a storage detective asks:
1. **Where does my storage stand right now?** *(Phase 01 — Live volume metrics, exact byte counts, stable volume tracking)*
2. **Where is space currently concentrated?** *(Phases 02–03 — High-speed async scanning & interactive storage explorer)*
3. **What actually changed between two points in time?** *(Phase 04 — Historical snapshots & Storage Detective diff explanations)*
4. **When did a sudden drop happen, and when will I run out?** *(Phases 05–06 — Lightweight background monitoring, alerts, safe cleanup guidance, and runway forecasting)*
5. **Can optional intelligence summarize complex growth patterns without sacrificing privacy?** *(Phase 07 — Opt-in local/BYOK explanations)*

## Non-Negotiable Product Pillars

- **Local-First & Offline Ready**: Every core feature works completely offline without accounts, logins, or cloud lock-in.
- **Evidence Over Guesswork**: Every number is backed by integer byte measurements from Windows APIs and versioned local SQLite storage.
- **Safe by Design**: Strictly read-only observation across volumes until explicit user-reviewed cleanup workflows in Phase 06; bounded own-app footprint so the storage tool never becomes the storage problem.
- **Calm, High-Signal Desktop Craft**: A dark-first, accessible Windows desktop experience designed for clarity, keyboard speed, and zero visual clutter.
