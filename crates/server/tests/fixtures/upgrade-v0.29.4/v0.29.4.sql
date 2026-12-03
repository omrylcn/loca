PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE admin_sessions (
            secret_hash TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            expires_at INTEGER NOT NULL
        );
INSERT INTO "admin_sessions" VALUES('dd696c9592ebb6bd251a51a44b8160a9b717cce3c5c0e8c1e8e7f557f03f55a2','Master','user',1796311648957);
INSERT INTO "admin_sessions" VALUES('a584f83b3de73420c6594e5651ce2f74872beff136168b7897becd2691804f91','fx-deputy','user',1796351248966);
CREATE TABLE admission_stock (
                id TEXT PRIMARY KEY,
                minted_by TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL,
                consumed_at INTEGER,
                consumed_by_name TEXT
            );
CREATE TABLE attachment_blobs (
                sha TEXT PRIMARY KEY,
                mime TEXT NOT NULL,
                size INTEGER NOT NULL,
                created_at INTEGER NOT NULL
            );
CREATE TABLE attachment_pending (
                sha TEXT NOT NULL,
                room TEXT NOT NULL,
                uploader TEXT NOT NULL,
                name TEXT NOT NULL,
                mime TEXT NOT NULL,
                size INTEGER NOT NULL,
                created_at INTEGER NOT NULL,
                PRIMARY KEY (sha, room)
            );
CREATE TABLE attachment_refs (
                room TEXT NOT NULL,
                message_id INTEGER NOT NULL,
                sha TEXT NOT NULL,
                name TEXT NOT NULL,
                mime TEXT NOT NULL,
                size INTEGER NOT NULL,
                created_at INTEGER NOT NULL,
                PRIMARY KEY (room, message_id, sha),
                FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
            );
CREATE TABLE attentions (
                id TEXT PRIMARY KEY,
                room TEXT NOT NULL,
                signal TEXT NOT NULL,
                owner TEXT,
                created_at INTEGER NOT NULL,
                delivered_at INTEGER,
                claimed_by TEXT,
                claimed_at INTEGER,
                resolved_at INTEGER
            );
CREATE TABLE bans (
                room TEXT NOT NULL,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,        -- 'ban' | 'mute'
                at INTEGER NOT NULL,
                authority_rank INTEGER NOT NULL DEFAULT 3,
                decided_by TEXT,
                PRIMARY KEY (room, name, kind)
            );
CREATE TABLE birebirs (
                room TEXT PRIMARY KEY,
                a TEXT NOT NULL,
                b TEXT NOT NULL,
                opened_by TEXT NOT NULL,
                opened_at INTEGER NOT NULL,
                master_called_by TEXT,
                master_since INTEGER,
                history_a INTEGER NOT NULL DEFAULT 0,
                history_b INTEGER NOT NULL DEFAULT 0, master_since_ordered INTEGER NOT NULL DEFAULT 0,
                UNIQUE (a, b)
            );
CREATE TABLE building_settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL,
        updated_by_principal TEXT,
        updated_at INTEGER NOT NULL
    );
INSERT INTO "building_settings" VALUES('smasters_already_in','[]',NULL,1796308048834);
CREATE TABLE building_settings_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        key TEXT NOT NULL,
        value TEXT NOT NULL,
        by_principal TEXT,
        at INTEGER NOT NULL
    );
CREATE TABLE care_marks (
                room TEXT NOT NULL,
                signal_key TEXT NOT NULL,
                last_signal_at INTEGER NOT NULL,
                signal_count INTEGER NOT NULL,
                PRIMARY KEY (room, signal_key)
            );
CREATE TABLE care_outbox (
                id TEXT PRIMARY KEY,
                attention_id TEXT NOT NULL DEFAULT '',
                delivery_room TEXT NOT NULL,
                owner TEXT NOT NULL,
                owner_principal_id TEXT,
                signal TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                acked_at INTEGER
            );
CREATE TABLE credentials (
                id TEXT PRIMARY KEY,
                principal_id TEXT NOT NULL REFERENCES principals(id),
                label TEXT NOT NULL,
                secret_hash TEXT NOT NULL UNIQUE,
                created_at INTEGER NOT NULL,
                last_used_at INTEGER,
                revoked_at INTEGER,
                legacy_source TEXT UNIQUE
            , issued_by_principal TEXT);
INSERT INTO "credentials" VALUES('cr_453ad34ce65348d0649689eaea41aeac','pr_f774c155e4f26d2d2ef8a3bdae82bcba','Root recovery','c422f8729f69e7b561118d05e44fdb341f20edf03cc783524e3a4dec6cd37cdb',1796308048930,1796308048985,NULL,'admin:c422f8729f69e7b561118d05e44fdb341f20edf03cc783524e3a4dec6cd37cdb',NULL);
INSERT INTO "credentials" VALUES('cr_bae7df9d0c0104bf26cc48f660ff9763','pr_352616710d783b207d53efeee15b8141','Smaster access','013bce41ede047a20706ad312e223e0b716e9be1f7d74782e04c803d9673c7ee',1796308048962,1796308048966,NULL,'smaster:013bce41ede047a20706ad312e223e0b716e9be1f7d74782e04c803d9673c7ee',NULL);
INSERT INTO "credentials" VALUES('cr_cc33c53bdaaf78c1572c3991e828b831','pr_2e91f4c06b6586fb5513b6f267ffd128','Member access','ed1e845119f5c3cb12584ed10e9f7ef74387c34e461e60520e045dda164fd3cc',1796308048973,1796308048978,NULL,'member:ed1e845119f5c3cb12584ed10e9f7ef74387c34e461e60520e045dda164fd3cc',NULL);
INSERT INTO "credentials" VALUES('cr_7485c69c1663a854606755aea956c8bc','pr_6887eb0dcba5401d8e6a762cee557fb9','Member access','d06ec354759640e413eb7da7b0b5fda09d2709a32ce74ee3ddfed61b4324033a',1796308048981,NULL,NULL,'member:d06ec354759640e413eb7da7b0b5fda09d2709a32ce74ee3ddfed61b4324033a',NULL);
INSERT INTO "credentials" VALUES('cr_108fa21db4dab1f75d7a8cfb9e803733','pr_0be09f64d243e220c4994ca15b7fd389','Smaster access','bf64c8b5d778eaa9e72aa9cd996e9b352433428089eb806f07a33ed44333d5f0',1796308048985,NULL,NULL,'smaster:bf64c8b5d778eaa9e72aa9cd996e9b352433428089eb806f07a33ed44333d5f0',NULL);
CREATE TABLE goals (
                id INTEGER NOT NULL,
                room TEXT NOT NULL,
                outcome TEXT NOT NULL,
                checkpoint TEXT,
                stale_after_secs INTEGER,
                created_by TEXT NOT NULL,
                completion TEXT NOT NULL,
                task_ids TEXT NOT NULL,
                status TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                progress_at INTEGER NOT NULL,
                closed_at INTEGER,
                PRIMARY KEY (room, id)
            );
CREATE TABLE group_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        group_id TEXT NOT NULL,
        action TEXT NOT NULL,
        subject TEXT,
        by_principal TEXT,
        at INTEGER NOT NULL
    );
CREATE TABLE group_members (
        group_id TEXT NOT NULL REFERENCES groups(id),
        principal_id TEXT NOT NULL,
        added_by TEXT,
        added_at INTEGER NOT NULL,
        PRIMARY KEY (group_id, principal_id)
    );
CREATE TABLE group_rooms (
        room TEXT PRIMARY KEY,
        group_id TEXT NOT NULL REFERENCES groups(id),
        set_by TEXT,
        set_at INTEGER NOT NULL
    );
CREATE TABLE groups (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        founder TEXT NOT NULL,
        owner TEXT,
        created_at INTEGER NOT NULL,
        archived_at INTEGER,
        deleted_at INTEGER
    );
CREATE TABLE invites (
            id TEXT PRIMARY KEY,
            secret_hash TEXT NOT NULL UNIQUE,
            fingerprint TEXT NOT NULL,
            room TEXT NOT NULL,
            member_id TEXT NOT NULL DEFAULT '',
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            issued_at INTEGER NOT NULL,
            issued_by TEXT NOT NULL,
            revoked_at INTEGER,
            delivery_token TEXT,
            first_used_at INTEGER
        );
CREATE TABLE join_requests (
                id TEXT PRIMARY KEY,
                secret_hash TEXT NOT NULL,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,
                status TEXT NOT NULL
                    CHECK (status IN ('pending', 'approving', 'approved', 'denied')),
                created_at INTEGER NOT NULL,
                decided_at INTEGER,
                decided_by TEXT,
                mb_token TEXT,
                bootstrap_delivered_at INTEGER
            , bootstrap_acked_at INTEGER, bootstrap_expired_at INTEGER);
CREATE TABLE journal (
                id INTEGER NOT NULL,
                room TEXT NOT NULL,
                by TEXT NOT NULL,
                by_type TEXT NOT NULL,
                text TEXT NOT NULL,
                at INTEGER NOT NULL,
                PRIMARY KEY (room, id)
            );
CREATE TABLE loca_lessons (
        room TEXT NOT NULL,
        id INTEGER NOT NULL,
        text TEXT NOT NULL,
        source TEXT NOT NULL,
        task INTEGER,
        proposed_by TEXT NOT NULL,
        proposed_at INTEGER NOT NULL,
        status TEXT NOT NULL,
        decided_by TEXT,
        decided_at INTEGER,
        vault_rev INTEGER,
        PRIMARY KEY (room, id)
    );
CREATE TABLE loca_memory (
                room TEXT PRIMARY KEY,
                owner TEXT,
                short TEXT NOT NULL DEFAULT '',
                long TEXT NOT NULL DEFAULT '',
                short_updated_at INTEGER,
                long_updated_at INTEGER,
                version INTEGER NOT NULL DEFAULT 0
            , owner_principal_id TEXT REFERENCES principals(id));
CREATE TABLE loca_memory_entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                room TEXT NOT NULL,
                text TEXT NOT NULL,
                decided_by TEXT NOT NULL,
                decided_at INTEGER NOT NULL
            );
CREATE TABLE loca_mentat (
        room TEXT PRIMARY KEY,
        topic TEXT NOT NULL,
        mentat TEXT,
        mentat_principal TEXT,
        founder TEXT,
        limits TEXT NOT NULL,
        set_by TEXT NOT NULL,
        set_at INTEGER NOT NULL
    );
CREATE TABLE loca_vault (
        room TEXT NOT NULL,
        rev INTEGER NOT NULL,
        body TEXT NOT NULL,
        updated_by TEXT NOT NULL,
        updated_by_type TEXT NOT NULL,
        updated_by_principal TEXT,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (room, rev)
    );
CREATE TABLE loca_wiki (
                room TEXT PRIMARY KEY,
                editor_principal TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 0,
                interval_messages INTEGER NOT NULL DEFAULT 30,
                revision INTEGER NOT NULL DEFAULT 0,
                reviewed_through INTEGER NOT NULL DEFAULT 0,
                reviewed_at INTEGER,
                edited_at INTEGER
            );
CREATE TABLE loca_wiki_batches (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                room TEXT NOT NULL,
                editor_principal TEXT NOT NULL,
                after_id INTEGER NOT NULL,
                through_id INTEGER NOT NULL,
                status TEXT NOT NULL DEFAULT 'queued',
                reason TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                epoch INTEGER NOT NULL DEFAULT 0,
                attempts INTEGER NOT NULL DEFAULT 0,
                lease_expires_at INTEGER NOT NULL DEFAULT 0
            );
CREATE TABLE loca_wiki_history (
                room TEXT NOT NULL,
                slug TEXT NOT NULL,
                revision INTEGER NOT NULL,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                sources TEXT NOT NULL,
                editor_principal TEXT NOT NULL,
                reason TEXT NOT NULL,
                edited_at INTEGER NOT NULL,
                PRIMARY KEY(room, slug, revision)
            );
CREATE TABLE loca_wiki_leases (
                batch_id INTEGER NOT NULL,
                epoch INTEGER NOT NULL,
                started_at INTEGER NOT NULL,
                PRIMARY KEY(batch_id, epoch)
            );
CREATE TABLE loca_wiki_pages (
                room TEXT NOT NULL,
                slug TEXT NOT NULL,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                sources TEXT NOT NULL,
                revision INTEGER NOT NULL,
                PRIMARY KEY(room, slug)
            );
CREATE TABLE loca_wiki_receipts (
                room TEXT NOT NULL,
                batch_id INTEGER NOT NULL,
                epoch INTEGER NOT NULL,
                editor_principal TEXT NOT NULL,
                request TEXT NOT NULL,
                revision INTEGER NOT NULL,
                PRIMARY KEY(room, batch_id, epoch)
            );
CREATE TABLE master_agent_admissions (
        claim_hash TEXT PRIMARY KEY,
        principal_id TEXT NOT NULL,
        room TEXT NOT NULL,
        member_id TEXT NOT NULL,
        name TEXT NOT NULL,
        delivery_token TEXT,
        created_at INTEGER NOT NULL,
        acked_at INTEGER,
        seated_at INTEGER
    );
CREATE TABLE master_agent_locas (
        room TEXT PRIMARY KEY,
        principal_id TEXT NOT NULL,
        group_id TEXT NOT NULL,
        opened_at INTEGER NOT NULL
    );
CREATE TABLE master_agents (
        management_id TEXT PRIMARY KEY,
        secret_hash TEXT NOT NULL UNIQUE,
        principal_id TEXT NOT NULL UNIQUE REFERENCES principals(id),
        credential_id TEXT NOT NULL UNIQUE REFERENCES credentials(id),
        fingerprint TEXT NOT NULL,
        name TEXT NOT NULL,
        appointed_by TEXT NOT NULL,
        appointed_at INTEGER NOT NULL,
        revoked_at INTEGER
    );
CREATE TABLE member_suspensions (
            member_id TEXT PRIMARY KEY REFERENCES members(id),
            suspended_at INTEGER NOT NULL,
            reason TEXT NOT NULL
        );
CREATE TABLE members (
            id TEXT PRIMARY KEY,
            secret_hash TEXT NOT NULL UNIQUE,
            principal_id TEXT NOT NULL UNIQUE REFERENCES principals(id),
            credential_id TEXT NOT NULL UNIQUE REFERENCES credentials(id),
            fingerprint TEXT NOT NULL,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            joined_at INTEGER NOT NULL,
            admitted_by TEXT NOT NULL,
            revoked_at INTEGER
        );
INSERT INTO "members" VALUES('mbid_cc33c53bdaaf78c1572c3991e828b831','ed1e845119f5c3cb12584ed10e9f7ef74387c34e461e60520e045dda164fd3cc','pr_2e91f4c06b6586fb5513b6f267ffd128','cr_cc33c53bdaaf78c1572c3991e828b831','mb_83cb…','fx-ada','user',1796308048973,'master',NULL);
INSERT INTO "members" VALUES('mbid_7485c69c1663a854606755aea956c8bc','d06ec354759640e413eb7da7b0b5fda09d2709a32ce74ee3ddfed61b4324033a','pr_6887eb0dcba5401d8e6a762cee557fb9','cr_7485c69c1663a854606755aea956c8bc','mb_1bd0…','fx-bot','agent',1796308048981,'master',NULL);
CREATE TABLE membership_claims (
                credential_id TEXT PRIMARY KEY REFERENCES credentials(id),
                invite_id TEXT NOT NULL,
                claim_hash TEXT,
                claimed_at INTEGER NOT NULL,
                delivery_token TEXT,
                acked_at INTEGER,
                expired_at INTEGER,
                UNIQUE (invite_id, claim_hash)
            );
CREATE TABLE mentat_requests (
        room TEXT NOT NULL,
        id INTEGER NOT NULL,
        status TEXT NOT NULL,
        ended_at INTEGER,
        data TEXT NOT NULL,
        PRIMARY KEY (room, id)
    );
CREATE TABLE message_reactions (
                room TEXT NOT NULL,
                message_id INTEGER NOT NULL,
                principal TEXT NOT NULL,
                reactor TEXT NOT NULL,
                emoji TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                PRIMARY KEY (room, message_id, principal, emoji),
                FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
            );
CREATE TABLE messages (
                id INTEGER PRIMARY KEY,
                room TEXT NOT NULL,
                sender TEXT NOT NULL,
                sender_type TEXT NOT NULL,
                target TEXT,
                text TEXT NOT NULL,
                reply_to INTEGER,
                ts INTEGER NOT NULL,
                kind TEXT NOT NULL DEFAULT 'say'
            , principal TEXT, op_id TEXT, attachments TEXT, sender_principal TEXT);
INSERT INTO "messages" VALUES(3,'iye','loca','user',NULL,'`fx-deputy` (Smaster) came in for the first time — given the rank by the Master.',NULL,1796308048968,'announce','loca','arrival:pr_352616710d783b207d53efeee15b8141',NULL,NULL);
INSERT INTO "messages" VALUES(4,'iye','loca','user',NULL,'`fx-ada` (user) joined the Building — admitted by the Master.',NULL,1796308048974,'announce','loca','arrival:pr_2e91f4c06b6586fb5513b6f267ffd128',NULL,NULL);
INSERT INTO "messages" VALUES(6,'iye','loca','user',NULL,'`fx-bot` (agent) joined the Building — admitted by the Master.',NULL,1796308048982,'announce','loca','arrival:pr_6887eb0dcba5401d8e6a762cee557fb9',NULL,NULL);
CREATE TABLE note_revisions (
                room TEXT NOT NULL,
                key TEXT NOT NULL,
                rev INTEGER NOT NULL,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                updated_by TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (room, key, rev)
            );
CREATE TABLE notes (
                room TEXT NOT NULL,
                key TEXT NOT NULL,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                can_write TEXT NOT NULL,   -- JSON array
                updated_by TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                rev INTEGER NOT NULL,
                PRIMARY KEY (room, key)
            );
CREATE TABLE notification_receipts (
        notification_id INTEGER NOT NULL REFERENCES notifications(id),
        principal_id TEXT NOT NULL,
        read_at INTEGER, delivered_at INTEGER,
        PRIMARY KEY (notification_id, principal_id)
    );
CREATE TABLE notifications (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        sender_principal TEXT NOT NULL,
        sender_name TEXT NOT NULL,
        audience TEXT NOT NULL,
        title TEXT NOT NULL,
        body TEXT NOT NULL,
        created_at INTEGER NOT NULL
    );
CREATE TABLE pairing_log (
                id TEXT PRIMARY KEY,
                fingerprint TEXT NOT NULL,
                issued_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL,
                session_ttl_ms INTEGER NOT NULL,
                used_at INTEGER,
                superseded_at INTEGER
            );
INSERT INTO "pairing_log" VALUES('pl_4881cf38b309dcf6f730638c','pair_3792…',1796308048955,1796308348955,3600000,1796308048957,NULL);
CREATE TABLE principal_preferences (
                principal_id TEXT PRIMARY KEY REFERENCES principals(id),
                json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
CREATE TABLE principal_sessions (
                id TEXT PRIMARY KEY,
                principal_id TEXT NOT NULL REFERENCES principals(id),
                credential_id TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL,
                revoked_at INTEGER,
                FOREIGN KEY (credential_id, principal_id)
                    REFERENCES credentials(id, principal_id)
            );
INSERT INTO "principal_sessions" VALUES('dd696c9592ebb6bd251a51a44b8160a9b717cce3c5c0e8c1e8e7f557f03f55a2','pr_f774c155e4f26d2d2ef8a3bdae82bcba','cr_453ad34ce65348d0649689eaea41aeac',1796308048957,1796311648957,NULL);
INSERT INTO "principal_sessions" VALUES('a584f83b3de73420c6594e5651ce2f74872beff136168b7897becd2691804f91','pr_352616710d783b207d53efeee15b8141','cr_bae7df9d0c0104bf26cc48f660ff9763',1796308048966,1796351248966,NULL);
INSERT INTO "principal_sessions" VALUES('c3ce48f1303cadc68a5c30348600b406297bb26b734b1060c491bc6c7a8074e8','pr_2e91f4c06b6586fb5513b6f267ffd128','cr_cc33c53bdaaf78c1572c3991e828b831',1796308048978,1796351248978,NULL);
CREATE TABLE principals (
                id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                kind TEXT NOT NULL CHECK (kind IN ('human', 'agent')),
                building_role TEXT NOT NULL
                    CHECK (building_role IN ('master', 'smaster', 'member', 'master_agent')),
                created_at INTEGER NOT NULL,
                disabled_at INTEGER
            , full_name TEXT, icon TEXT, avatar_color TEXT, avatar_shape TEXT);
INSERT INTO "principals" VALUES('pr_f774c155e4f26d2d2ef8a3bdae82bcba','Master','human','master',1796308048930,NULL,NULL,NULL,NULL,NULL);
INSERT INTO "principals" VALUES('pr_352616710d783b207d53efeee15b8141','fx-deputy','human','smaster',1796308048962,NULL,NULL,NULL,NULL,NULL);
INSERT INTO "principals" VALUES('pr_2e91f4c06b6586fb5513b6f267ffd128','fx-ada','human','member',1796308048973,NULL,NULL,NULL,NULL,NULL);
INSERT INTO "principals" VALUES('pr_6887eb0dcba5401d8e6a762cee557fb9','fx-bot','agent','member',1796308048981,NULL,NULL,NULL,NULL,NULL);
INSERT INTO "principals" VALUES('pr_0be09f64d243e220c4994ca15b7fd389','yeni-9c59','human','smaster',1796308048985,NULL,NULL,NULL,NULL,NULL);
CREATE TABLE room_operator_assignments (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                room TEXT NOT NULL,
                principal_id TEXT NOT NULL REFERENCES principals(id),
                appointed_by_principal_id TEXT NOT NULL REFERENCES principals(id),
                appointed_by_role TEXT NOT NULL
                    CHECK (appointed_by_role IN ('master', 'smaster', 'member')),
                appointed_at INTEGER NOT NULL,
                revoked_at INTEGER
            );
CREATE TABLE rooms (
                room TEXT PRIMARY KEY,
                mode TEXT NOT NULL,        -- JSON ChatMode
                settings TEXT NOT NULL     -- JSON RoomSettings
            , sealed_at INTEGER);
INSERT INTO "rooms" VALUES('iye','{"mode":"free"}','{"rate_limit":10,"rate_window_secs":30,"live":false,"archived":false,"live_timeout_secs":120,"live_people_idle_secs":600,"operators":[],"turn_max_messages":4,"turn_idle_ms":1500,"turn_max_wait_ms":15000,"care_wait_secs":120,"care_cooldown_secs":300,"care_max_attempts":2,"care_context_messages":8,"care_recipient":{"kind":"lead"},"care_goal_secs":0,"care_task_secs":0,"care_silence_secs":0}',NULL);
CREATE TABLE smasters (
            management_id TEXT PRIMARY KEY,
            secret_hash TEXT NOT NULL UNIQUE,
            principal_id TEXT NOT NULL UNIQUE REFERENCES principals(id),
            credential_id TEXT NOT NULL UNIQUE REFERENCES credentials(id),
            fingerprint TEXT NOT NULL,
            name TEXT NOT NULL,
            issued_at INTEGER NOT NULL,
            revoked_at INTEGER
        );
INSERT INTO "smasters" VALUES('smid_bae7df9d0c0104bf26cc48f660ff9763','013bce41ede047a20706ad312e223e0b716e9be1f7d74782e04c803d9673c7ee','pr_352616710d783b207d53efeee15b8141','cr_bae7df9d0c0104bf26cc48f660ff9763','sm_43ad…','fx-deputy',1796308048962,NULL);
INSERT INTO "smasters" VALUES('smid_108fa21db4dab1f75d7a8cfb9e803733','bf64c8b5d778eaa9e72aa9cd996e9b352433428089eb806f07a33ed44333d5f0','pr_0be09f64d243e220c4994ca15b7fd389','cr_108fa21db4dab1f75d7a8cfb9e803733','sm_5c66…','yeni-9c59',1796308048985,NULL);
CREATE TABLE storage_maintenance (
        task TEXT PRIMARY KEY,
        since INTEGER NOT NULL
    );
CREATE TABLE task_reviews (
        room TEXT NOT NULL,
        task_id INTEGER NOT NULL,
        seq INTEGER NOT NULL,
        kind TEXT NOT NULL,
        by_name TEXT NOT NULL,
        at INTEGER NOT NULL,
        text TEXT,
        PRIMARY KEY (room, task_id, seq)
    );
CREATE TABLE tasks (
                id INTEGER NOT NULL,
                room TEXT NOT NULL,
                title TEXT NOT NULL,
                created_by TEXT NOT NULL,
                from_message INTEGER,
                assigned_to TEXT,
                status TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                progress_at INTEGER NOT NULL,
                closed_at INTEGER, assigned_principal TEXT, assigned_by TEXT, assigned_as TEXT, created_as TEXT, created_principal TEXT, review_note TEXT, review_reason TEXT,
                PRIMARY KEY (room, id)
            );
CREATE TABLE waits (
                room TEXT NOT NULL,
                waiter TEXT NOT NULL,
                waiting_for TEXT NOT NULL,
                reason TEXT NOT NULL,
                since INTEGER NOT NULL,
                last_signal_at INTEGER,
                signal_count INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (room, waiter)
            );
CREATE TABLE wiki_context_receipts (
                room TEXT NOT NULL, principal TEXT NOT NULL, context_id TEXT NOT NULL,
                packet_id TEXT NOT NULL, revision INTEGER NOT NULL,
                selection_version INTEGER NOT NULL, accepted_at INTEGER NOT NULL,
                PRIMARY KEY(room, principal, context_id, packet_id)
            );
CREATE TABLE wiki_context_selection (
                room TEXT NOT NULL, principal TEXT NOT NULL, slugs TEXT NOT NULL,
                reason TEXT NOT NULL, version INTEGER NOT NULL DEFAULT 1,
                requested_at INTEGER NOT NULL, PRIMARY KEY(room, principal)
            );
CREATE TABLE wiki_native_runtime (
                room TEXT NOT NULL, principal TEXT NOT NULL, runtime TEXT NOT NULL,
                ready_at INTEGER NOT NULL, PRIMARY KEY(room, principal)
            );
CREATE INDEX idx_messages_room ON messages(room, id);
CREATE INDEX message_reactions_room
                ON message_reactions(room, message_id);
CREATE INDEX loca_memory_entries_room
                ON loca_memory_entries(room, id);
CREATE UNIQUE INDEX wiki_one_active_batch
                ON loca_wiki_batches(room)
                WHERE status IN ('queued', 'running', 'blocked');
CREATE UNIQUE INDEX goals_one_active
                ON goals(room) WHERE status = 'active';
CREATE INDEX care_outbox_delivery
                ON care_outbox(delivery_room, owner, acked_at);
CREATE INDEX attentions_room
                ON attentions(room, created_at, id);
CREATE INDEX journal_room ON journal(room, id);
CREATE UNIQUE INDEX principals_one_master
                ON principals(building_role) WHERE building_role = 'master' AND disabled_at IS NULL;
CREATE INDEX credentials_principal
                ON credentials(principal_id, revoked_at);
CREATE UNIQUE INDEX credentials_owner
                ON credentials(id, principal_id);
CREATE INDEX principal_sessions_principal
                ON principal_sessions(principal_id, revoked_at, expires_at);
CREATE UNIQUE INDEX room_operator_one_active
                ON room_operator_assignments(room) WHERE revoked_at IS NULL;
CREATE INDEX room_operator_history
                ON room_operator_assignments(room, appointed_at, id);
CREATE INDEX admission_stock_available
                ON admission_stock(consumed_at, expires_at);
CREATE INDEX join_requests_pending
                ON join_requests(status, created_at);
CREATE INDEX attachment_refs_room_sha
                ON attachment_refs(room, sha);
CREATE INDEX attachment_refs_sha
                ON attachment_refs(sha);
CREATE INDEX group_log_group ON group_log(group_id, id);
CREATE INDEX notifications_sender
        ON notifications(sender_principal, id);
CREATE INDEX notifications_sender_time
        ON notifications(sender_principal, created_at);
CREATE INDEX notification_receipts_principal
        ON notification_receipts(principal_id, notification_id);
CREATE INDEX invites_room ON invites(room);
CREATE UNIQUE INDEX idx_messages_operation
             ON messages(room, principal, op_id)
             WHERE principal IS NOT NULL AND op_id IS NOT NULL;
CREATE INDEX care_outbox_delivery_principal
                ON care_outbox(delivery_room, owner_principal_id, acked_at);
CREATE INDEX master_agent_locas_principal
        ON master_agent_locas(principal_id);
CREATE INDEX invites_member ON invites(member_id);
DELETE FROM "sqlite_sequence";
COMMIT;
