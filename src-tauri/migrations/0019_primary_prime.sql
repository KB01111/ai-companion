-- Preserve the last saved engine choice before removing the obsolete selector.
-- SQLite's migration transaction also commits the history record atomically.
INSERT INTO engine_preference_migrations
 (preference_key,legacy_engine,target_engine,state,source_updated_at,applied_at)
 SELECT 'appSettings.agentHarness',json_extract(value_json,'$.agentHarness'),
        'prime','applied',updated_at,CAST((julianday('now')-2440587.5)*86400000 AS INTEGER)
 FROM settings WHERE key='appSettings' AND json_valid(value_json)
 AND json_type(value_json,'$.agentHarness')='text'
 AND json_extract(value_json,'$.agentHarness')!='prime'
 ON CONFLICT(preference_key) DO UPDATE SET legacy_engine=excluded.legacy_engine,
 target_engine=excluded.target_engine,state=excluded.state,
 source_updated_at=excluded.source_updated_at,applied_at=excluded.applied_at;

UPDATE engine_preference_migrations SET state='applied',
 applied_at=CAST((julianday('now')-2440587.5)*86400000 AS INTEGER)
 WHERE preference_key='appSettings.agentHarness' AND state='pending';

UPDATE settings SET value_json=json_remove(value_json,'$.agentHarness'),
 updated_at=CAST((julianday('now')-2440587.5)*86400000 AS INTEGER)
 WHERE key='appSettings' AND json_valid(value_json)
 AND json_type(value_json,'$.agentHarness') IS NOT NULL;
