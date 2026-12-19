-- i128 Stellar transfer quantities fit exactly in PostgreSQL NUMERIC(39,0).
ALTER TABLE token_transfers ALTER COLUMN amount TYPE NUMERIC(39, 0)
    USING amount::numeric(39, 0);
