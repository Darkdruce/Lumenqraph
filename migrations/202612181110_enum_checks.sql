-- Enforce known enum-like values for new/updated rows without blocking rollout
-- on legacy data; existing rows can be validated after cleanup.
ALTER TABLE events ADD CONSTRAINT events_event_type_check
    CHECK (event_type IN ('contract', 'system', 'diagnostic')) NOT VALID;
ALTER TABLE webhook_deliveries ADD CONSTRAINT webhook_deliveries_status_check
    CHECK (status IN ('pending', 'delivered', 'failed')) NOT VALID;
ALTER TABLE contract_data ADD CONSTRAINT contract_data_durability_check
    CHECK (durability IN ('persistent', 'temporary')) NOT VALID;
ALTER TABLE api_keys ADD CONSTRAINT api_keys_tier_check
    CHECK (tier IN ('free', 'pro', 'enterprise')) NOT VALID;
