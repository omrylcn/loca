//! The HTTP handlers, one module per domain, and the request extraction and
//! authorization they share.
//!
//! `router.rs` composes the router and `main.rs` the shared state; these modules own request
//! extraction, authorization decisions, and domain-specific HTTP handlers.

mod access;
mod actor;
mod admin_console;
mod attachments;
mod attention;
mod backups;
mod board_off;
mod building_settings;
mod care_reply;
mod content;
mod coworker_manage;
mod coworker_rules;
mod coworkers;
mod dm;
mod door;
mod downloads;
mod emails;
mod extension_cards;
mod extensions;
mod groups;
mod join;
mod keys;
mod leaderboards;
mod lobby;
mod loca_files;
mod loca_removal;
mod master_agent;
mod meeting_stage;
mod meeting_text;
mod members;
mod membership;
mod mentat;
mod my_loca_agents;
mod notifications;
mod operators;
mod outbox;
mod outbox_locas;
mod outbox_model;
mod polls;
mod profile;
mod profile_picture;
mod rank_seats;
mod rate_window;
mod rooms;
mod routines;
mod search;
mod sessions;
mod static_assets;
mod vault;
mod wiki;
mod work;
pub(crate) use admin_console::{
    admin_console_admit, admin_console_approve_join_request, admin_console_deny_join_request,
    admin_console_index, admin_console_invite, admin_console_join_requests,
    admin_console_mint_stock, admin_console_pairing, admin_console_state,
};
pub(crate) use static_assets::{
    getting_started_doc, index, principles_en, principles_tr, web_asset,
};
pub(crate) use wiki::{
    claim_wiki_review, commit_wiki, configure_wiki, edit_wiki_page, finish_wiki_review, get_wiki,
    get_wiki_page, remove_wiki_page, renew_wiki_review, wiki_context, wiki_context_accept,
    wiki_context_offer, wiki_context_request, wiki_context_requests, wiki_maintenance_status,
    wiki_native_ready,
};

#[cfg(test)]
pub(crate) use access::mutation_actor;

pub(crate) use access::{
    actor_of, admin_token_of, ban_fence, is_admin_req, is_master_req, member_token_of,
    no_such_loca, pairing_code_of, require_membership, session_of, socket_sees_nothing,
    valid_identity_name, RoomAccess, SESSION_HEADER,
};
pub(crate) use attachments::{get_attachment, upload_attachment};
pub(crate) use attention::{
    ack_care, claim_attention, create_attention, list_attentions, report_runtime_health,
    resolve_attention,
};
pub(crate) use backups::{backup_drop, backup_now, backups_change, backups_list, building_space};
pub(crate) use building_settings::{get_building_settings, public_server, put_building_settings};
pub(crate) use care_reply::answer_summons;
pub(crate) use content::{
    append_long_memory, caretaker_memory, create_note, delete_note, get_journal, get_loca_memory,
    get_loca_memory_snapshot, get_note, get_notes, list_long_memory_entries, note_history,
    post_journal, post_message, search_room, set_loca_memory_owner, update_note,
    write_short_memory,
};
pub(crate) use coworker_manage::routes as coworker_manage_routes;
pub(crate) use coworker_rules::{
    accept_entry_request, ask_master_for_entry, coworker_pass_join, coworker_pass_leave,
    coworker_stay, decline_entry_request, pending, rules_refused,
};
pub(crate) use coworkers::{
    accept_coworker, ask_coworker, coworker_of, decline_coworker, own_coworker, set_coworker_of,
};
pub(crate) use dm::{
    dm_candidates_route, dm_close_route, dm_fence, dm_master_route, dm_overview_route,
    dm_seal_route, dm_witness_route, list_my_dms, open_dm_route,
};
pub(crate) use door::{door_claim, withdraw_door_claim};
pub(crate) use downloads::{download_skill_bundle, skill_bundle_manifest, skill_bundles_index};
pub(crate) use emails::{
    approve_key_claim, own_email, people_emails, refuse_key_claim, set_own_email, set_person_email,
};
pub(crate) use extensions::{extension_fence, extension_off, routes as extension_routes};
pub(crate) use groups::{
    create_group_route, delete_group_route, get_group, group_fence, group_log_route, list_groups,
    person_routes as group_person_routes, preview_loca_group_route, set_loca_group_route,
    update_group_route,
};
pub(crate) use join::{
    ack_join_request_route, approve_join_request_route, bootstrap_join_request_route,
    create_admission_stock_route, create_join_request_route, deny_join_request_route,
    get_admission_stock_route, get_join_request_route, list_join_requests_route,
};
pub(crate) use keys::{
    give_new_key_route, issue_key, list_keys, rename_smaster_route, revoke_key_route,
};
pub(crate) use leaderboards::routes as leaderboard_routes;
pub(crate) use lobby::{call_routes, lobby_ws_handler, release_self_from_loca};
pub(crate) use loca_files::list_loca_files;
pub(crate) use loca_removal::copies::{
    deleted_loca_drop, deleted_loca_keep, deleted_loca_zip, deleted_locas_list,
};
pub(crate) use loca_removal::{delete_loca_records, loca_archive};
pub(crate) use master_agent::{
    ack_admission, admit_into_loca, get_master_agent_setting, list_master_agents,
    master_agent_fence, put_master_agent_setting, revoke_master_agent_route,
};
pub(crate) use meeting_stage::routes as meeting_routes;
pub(crate) use members::{
    admit_member, caretaker_of_request, caretaker_refusal, caretaker_residents, caretaker_viewer,
    create_smaster, list_building_ranks, list_members, list_profiles, list_residents,
    list_smasters, rename_profile_route, revoke_member_route, revoke_smaster_route,
    set_member_suspension_route,
};
pub(crate) use membership::{
    ack_membership_claim_route, claim_membership, leave_building_route, whoami, NAME_WORN_RULE,
};
pub(crate) use mentat::{
    delete_mentat, end_mentat_consultation, get_mentat, get_mentat_history, join_mentat_request,
    list_mentats, mentat_refusal, merge_mentat_request, open_mentat_request, pause_mentat_line,
    put_mentat, resume_mentat_line, withdraw_mentat_request,
};
pub(crate) use my_loca_agents::{add_my_loca_agent, my_loca_agents, remove_my_loca_agent};
pub(crate) use notifications::{
    list_notifications, notification_audiences_route, notification_recipients_route,
    read_all_notifications_route, read_notification_route, send_notification_route,
    sent_notifications_route,
};
pub(crate) use operators::{
    appoint_loca_operator_route, get_loca_operator, revoke_loca_operator_route,
};
pub(crate) use outbox::{outbox_refusal, routes as outbox_routes};
pub(crate) use polls::routes as poll_routes;
pub(crate) use profile::{
    create_profile_credential_route, get_profile_card_of, get_profile_preferences,
    list_profile_credentials, profile_view, put_profile_card, put_profile_card_of,
    put_profile_preferences, revoke_profile_credential_route,
};
pub(crate) use profile_picture::{
    clear_own_profile_picture, clear_profile_picture_of, get_profile_picture, put_profile_picture,
    put_profile_picture_of, PICTURE_BODY_LIMIT,
};
pub(crate) use rank_seats::put_profile_seats;
pub(crate) use rooms::{
    caller_reach, create_invite, create_loca_route, delete_room, get_members, get_messages,
    get_mod, get_mode, get_settings, implicit_loca_refusal, list_building_bans, list_invites,
    list_rooms, moderate, post_typing, revoke_invite, room_decision_of, set_lead, set_mode,
    set_settings,
};
pub(crate) use routines::routes as routine_routes;
pub(crate) use search::search_building;
pub(crate) use sessions::{
    create_pairing_route, create_session_route, delete_session_route, pairing_ttl_ms,
};
pub(crate) use vault::{
    accept_lesson, dismiss_lesson, get_lessons, get_vault, get_vault_history, post_lesson,
    put_vault,
};
pub(crate) use work::{
    clear_wait, create_goal, create_task, get_task, list_goals, list_tasks, list_waits, set_wait,
    update_goal, update_task,
};

/// A hub answer this route does not expect (a variant its call cannot
/// produce today). Logged and answered 500 instead of panicking the request,
/// so a later change in the hub cannot turn one into a crash.
pub(crate) fn unexpected_answer(what: &'static str) -> axum::response::Response {
    use axum::response::IntoResponse;
    tracing::error!(
        what,
        "the hub answered with a variant this route does not expect"
    );
    axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
}
