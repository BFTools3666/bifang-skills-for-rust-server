CREATE TABLE verification_codes (
    target TEXT NOT NULL,
    purpose TEXT NOT NULL CHECK (purpose IN ('register', 'reset_password')),
    reservation_id TEXT,
    reserved_at INTEGER NOT NULL,
    reservation_day INTEGER NOT NULL,
    daily_count INTEGER NOT NULL CHECK (daily_count > 0),
    active_id TEXT,
    active_mac BLOB,
    active_expires_at INTEGER,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    PRIMARY KEY (target, purpose),
    CHECK (
        (active_id IS NULL AND active_mac IS NULL AND active_expires_at IS NULL) OR
        (active_id IS NOT NULL AND active_mac IS NOT NULL AND length(active_mac) = 32 AND active_expires_at IS NOT NULL)
    )
);
