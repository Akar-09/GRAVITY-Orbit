"""
Synthetic v1.3.0 -> v1.4.0 SQLite upgrade fixture seeder and verifier for CI.

Runs ONLY against a disposable CI runner's local GRAVITY database (never personal user data).
Seeds synthetic volumes, scan summaries, scan tree blobs, snapshots, and custom settings under
GRAVITY's v1.3.0 SQLite schema, then verifies 100% preservation and PRAGMA integrity_check = ok
after upgrading to v1.4.0 and after uninstall/reinstall.
"""

import json
import sqlite3
import sys

VOL_ID = "vol:{ci-synthetic-upgrade-vol}"
SCAN_1_ID = "ci-pre-upgrade-scan-001"
SCAN_2_ID = "ci-pre-upgrade-scan-002"
SNAP_1_ID = "ci-pre-upgrade-snap-001"
SNAP_2_ID = "ci-pre-upgrade-snap-002"

EXPECTED_SETTINGS = {
    "appearance": '"light"',
    "unit_system": '"decimal"',
    "close_to_tray_when_monitoring": "true",
    "ci_upgrade_sentinel": '"v130-history-preserved"',
}


def seed_db(db_path: str) -> None:
    conn = sqlite3.connect(db_path)
    try:
        conn.execute("PRAGMA foreign_keys = ON;")
        ic = conn.execute("PRAGMA integrity_check;").fetchall()
        if ic != [("ok",)]:
            raise RuntimeError(f"Pre-seed integrity check failed: {ic}")

        now_1 = "2026-12-20T10:00:00Z"
        now_2 = "2026-12-21T10:00:00Z"

        conn.execute(
            """
            INSERT OR REPLACE INTO volumes (
                volume_id, stable_id_kind, current_drive_letter, current_mount_point,
                label, file_system, drive_type, is_removable, first_seen_at, last_seen_at
            ) VALUES (?, 'volume_guid', 'C', 'C:\\', 'CI-System', 'NTFS', 'fixed', 0, ?, ?)
            """,
            (VOL_ID, now_1, now_2),
        )

        for key, value_json in EXPECTED_SETTINGS.items():
            conn.execute(
                """
                INSERT OR REPLACE INTO settings (key, value_json, updated_at)
                VALUES (?, ?, ?)
                """,
                (key, value_json, now_2),
            )

        for scan_id, started, finished, files_cnt, alloc_bytes, used_bytes, free_bytes in [
            (SCAN_1_ID, now_1, now_1, 120, 10_485_760, 50_000_000_000, 150_000_000_000),
            (SCAN_2_ID, now_2, now_2, 145, 25_165_824, 52_000_000_000, 148_000_000_000),
        ]:
            conn.execute(
                """
                INSERT OR REPLACE INTO scan_summaries (
                    scan_id, volume_id, mount_point_at_scan, started_at, finished_at,
                    duration_ms, outcome, failure_reason, files_count, folders_count,
                    scanned_logical_bytes, scanned_allocated_bytes,
                    volume_total_bytes_at_scan, volume_used_bytes_at_scan,
                    unaccounted_bytes, skipped_access_denied_count,
                    skipped_reparse_count, skipped_io_error_count,
                    vanished_during_scan_count, top_entries_json, skipped_samples_json,
                    volume_free_bytes_at_scan, caller_available_free_bytes_at_scan,
                    snapshot_skipped_reason
                ) VALUES (
                    ?, ?, 'C:\\', ?, ?,
                    250, 'completed', NULL, ?, 12,
                    ?, ?,
                    200000000000, ?,
                    0, 0,
                    0, 0,
                    0, '[]', '[]',
                    ?, ?,
                    NULL
                )
                """,
                (
                    scan_id,
                    VOL_ID,
                    started,
                    finished,
                    files_cnt,
                    alloc_bytes,
                    alloc_bytes,
                    used_bytes,
                    free_bytes,
                    free_bytes,
                ),
            )

            blob = json.dumps({"ci_synthetic_scan": scan_id}).encode("utf-8")
            conn.execute(
                """
                INSERT OR REPLACE INTO scan_tree_blobs (
                    scan_id, volume_id, format_version, encoding,
                    uncompressed_bytes, blob_bytes, created_at, tree_blob
                ) VALUES (?, ?, 1, 'raw_v1', ?, ?, ?, ?)
                """,
                (scan_id, VOL_ID, len(blob), len(blob), finished, blob),
            )

        conn.execute(
            """
            INSERT OR REPLACE INTO latest_volume_trees (volume_id, scan_id, updated_at)
            VALUES (?, ?, ?)
            """,
            (VOL_ID, SCAN_2_ID, now_2),
        )

        conn.execute(
            """
            INSERT OR REPLACE INTO scan_snapshots (
                snapshot_id, volume_id, scan_id, captured_at, saved_at,
                label, is_baseline, capture_mode
            ) VALUES (?, ?, ?, ?, ?, 'CI v1.3.0 Baseline', 1, 'manual_baseline')
            """,
            (SNAP_1_ID, VOL_ID, SCAN_1_ID, now_1, now_1),
        )
        conn.execute(
            """
            INSERT OR REPLACE INTO scan_snapshots (
                snapshot_id, volume_id, scan_id, captured_at, saved_at,
                label, is_baseline, capture_mode
            ) VALUES (?, ?, ?, ?, ?, 'CI v1.3.0 Follow-up', 0, 'manual_snapshot')
            """,
            (SNAP_2_ID, VOL_ID, SCAN_2_ID, now_2, now_2),
        )

        conn.commit()
        conn.execute("PRAGMA wal_checkpoint(TRUNCATE);")
        print("SEED_UPGRADE_DB=PASS")
    finally:
        conn.close()


def verify_db(db_path: str, phase: str) -> None:
    uri = "file:" + db_path.replace("\\", "/") + "?mode=ro"
    conn = sqlite3.connect(uri, uri=True)
    try:
        ic = conn.execute("PRAGMA integrity_check;").fetchall()
        if ic != [("ok",)]:
            raise RuntimeError(f"[{phase}] PRAGMA integrity_check failed: {ic}")

        vols = [
            r[0]
            for r in conn.execute(
                "SELECT volume_id FROM volumes WHERE volume_id = ?", (VOL_ID,)
            ).fetchall()
        ]
        if vols != [VOL_ID]:
            raise RuntimeError(f"[{phase}] Missing synthetic volume: {vols}")

        scans = sorted(
            r[0]
            for r in conn.execute(
                "SELECT scan_id FROM scan_summaries WHERE volume_id = ?", (VOL_ID,)
            ).fetchall()
        )
        if scans != [SCAN_1_ID, SCAN_2_ID]:
            raise RuntimeError(f"[{phase}] Pre-upgrade scans not preserved: {scans}")

        snaps = sorted(
            (r[0], r[1], r[2])
            for r in conn.execute(
                "SELECT snapshot_id, scan_id, is_baseline FROM scan_snapshots WHERE volume_id = ?",
                (VOL_ID,),
            ).fetchall()
        )
        expected_snaps = [
            (SNAP_1_ID, SCAN_1_ID, 1),
            (SNAP_2_ID, SCAN_2_ID, 0),
        ]
        if snaps != expected_snaps:
            raise RuntimeError(
                f"[{phase}] Pre-upgrade snapshots mismatch: got {snaps}, expected {expected_snaps}"
            )

        blobs = sorted(
            r[0]
            for r in conn.execute(
                "SELECT scan_id FROM scan_tree_blobs WHERE volume_id = ?", (VOL_ID,)
            ).fetchall()
        )
        if blobs != [SCAN_1_ID, SCAN_2_ID]:
            raise RuntimeError(f"[{phase}] Scan tree blobs not preserved: {blobs}")

        settings = dict(
            conn.execute(
                "SELECT key, value_json FROM settings WHERE key IN (?, ?, ?, ?)",
                tuple(EXPECTED_SETTINGS.keys()),
            ).fetchall()
        )
        for k, expected_v in EXPECTED_SETTINGS.items():
            if settings.get(k) != expected_v:
                raise RuntimeError(
                    f"[{phase}] Setting '{k}' mismatch: got {settings.get(k)!r}, expected {expected_v!r}"
                )

        print(
            f"VERIFY_UPGRADE_DB[{phase}]=PASS "
            f"(integrity=ok, scans={len(scans)}, snapshots={len(snaps)}, settings={len(settings)})"
        )
    finally:
        conn.close()


if __name__ == "__main__":
    if len(sys.argv) < 3:
        print("Usage: seed_and_verify_upgrade_db.py <seed|verify> <db_path> [phase]")
        sys.exit(2)
    cmd = sys.argv[1]
    path = sys.argv[2]
    if cmd == "seed":
        seed_db(path)
    elif cmd == "verify":
        phase_label = sys.argv[3] if len(sys.argv) > 3 else "upgrade"
        verify_db(path, phase_label)
    else:
        print(f"Unknown command: {cmd}")
        sys.exit(2)
