//! The Outbox an agent arrives with, written inside the transaction that brings it: an accept of its request, or its admission.

use protocol::{OutboxCheck, OutboxDefault, OutboxPolicy};
use rusqlite::{params, OptionalExtension, Transaction};

use super::bound::{ChoiceRefused, OutboxSettings};
use super::model::{default_in, log, settings_in, take_accept_choice, write_check, write_policy};

/// Where a choice made before lands: the settings that bound it, and
/// whether the coworker rules are off. Off, no Outbox works, yet a person's
/// or the Building's choice for an agent that arrives meanwhile is not
/// lost: it is written as it would be with the rules on, holds nobody, and
/// holds once they are.
struct Landing {
    settings: OutboxSettings,
    off: bool,
}

fn landing_in(tx: &Transaction<'_>, available: bool) -> rusqlite::Result<Landing> {
    let off = !crate::store::building_settings::coworker_rules_in(tx)?;
    Ok(Landing {
        settings: settings_in(tx, available || off)?,
        off,
    })
}

/// `choice` as it is written while the rules are off, unseen by anyone: it
/// never lowers the policy `agent` has, and where that one is kept the check
/// step is the more careful of the two.
fn careful_in(
    tx: &Transaction<'_>,
    agent: &str,
    choice: OutboxDefault,
) -> rusqlite::Result<OutboxDefault> {
    let one = |sql: &str| {
        tx.query_row(sql, params![agent], |r| r.get::<_, String>(0))
            .optional()
    };
    let policy = one("SELECT policy FROM outbox_policies WHERE agent_principal = ?1")?
        .map_or(OutboxPolicy::Free, |word| OutboxPolicy::from_stored(&word));
    if policy <= choice.policy {
        return Ok(choice);
    }
    let check = one("SELECT check_step FROM outbox_checks WHERE agent_principal = ?1")?
        .map_or(OutboxCheck::Me, |word| OutboxCheck::from_word(&word));
    // `ALL` runs from a person's own check to the model sending.
    let rank = |c: OutboxCheck| OutboxCheck::ALL.iter().position(|one| *one == c);
    Ok(OutboxDefault {
        policy,
        check: if rank(check) < rank(choice.check) {
            check
        } else {
            choice.check
        },
    })
}

/// What a human's accept of an agent's own request writes for the agent's
/// Outbox, inside the accept's transaction: the choice made at this Accept
/// (`chosen`, refused below the Building's bound), else the one kept while
/// it waited for the Master, else the human's default, each kept choice
/// bounded as it lands. Nothing is written when there is none. A person's
/// own ask the Master approves keeps the agent's Outbox: its caller does
/// not come here. While the coworker rules are off it is written for when
/// they are on (`landing_in`), and a choice made now is refused.
pub(in crate::store) fn outbox_on_accept(
    tx: &Transaction<'_>,
    request: i64,
    (agent, human): (&str, &str),
    (actor, chosen): (&str, Option<OutboxDefault>),
    (at, available): (u64, bool),
) -> rusqlite::Result<Result<(), ChoiceRefused>> {
    let Landing { settings, off } = landing_in(tx, available)?;
    if off && chosen.is_some_and(|c| c.policy != OutboxPolicy::Free) {
        return Ok(Err(ChoiceRefused::Unavailable));
    }
    // Off, the page asks nothing: `free` from it is no choice.
    let chosen = chosen.filter(|_| !off);
    let kept = take_accept_choice(tx, request)?;
    let (what, choice) = match (chosen, kept) {
        (Some(chosen), _) => {
            if let Err(refused) = settings.allows(Some(chosen.policy), Some(chosen.check)) {
                return Ok(Err(refused));
            }
            ("accept", chosen)
        }
        (None, Some(kept)) => ("accept", settings.bounded(kept)),
        (None, None) => match default_in(tx, human)? {
            Some(default) => ("default", settings.bounded(default)),
            None => return Ok(Ok(())),
        },
    };
    let choice = if off {
        careful_in(tx, agent, choice)?
    } else {
        choice
    };
    write_policy(tx, agent, choice.policy, human, at)?;
    write_check(tx, agent, choice.check, human, at)?;
    log(
        tx,
        (actor, what),
        Some(agent),
        &format!(
            "policy={} check={}",
            choice.policy.word(),
            choice.check.word()
        ),
        at,
    )?;
    Ok(Ok(()))
}

/// A new agent's Outbox, written inside its admission's transaction (by
/// `loca`, logged): the default of the coworker named with it (`coworker`),
/// when they set one ("Agents that become mine later"), else the Building's
/// policy for a new agent; bounded as it lands (`OutboxSettings::bounded`:
/// free where the Outbox cannot work; while the coworker rules are off,
/// for when they are on: `landing_in`). Nothing when it would be free with
/// `me`. `false` when nothing was written.
pub(in crate::store) fn admitted_outbox_in(
    tx: &Transaction<'_>,
    agent: &str,
    coworker: Option<&str>,
    (at, available): (u64, bool),
) -> rusqlite::Result<bool> {
    let settings = landing_in(tx, available)?.settings;
    let named = match coworker {
        Some(human) => default_in(tx, human)?,
        None => None,
    };
    let (what, chosen) = match named {
        Some(default) => ("admitted_default", settings.bounded(default)),
        None => (
            "admitted",
            settings.bounded(OutboxDefault {
                policy: settings.new_agent_policy,
                check: OutboxCheck::Me,
            }),
        ),
    };
    if chosen.policy == OutboxPolicy::Free && chosen.check == OutboxCheck::Me {
        return Ok(false);
    }
    write_policy(tx, agent, chosen.policy, "loca", at)?;
    write_check(tx, agent, chosen.check, "loca", at)?;
    log(
        tx,
        ("loca", what),
        Some(agent),
        &format!(
            "policy={} check={}",
            chosen.policy.word(),
            chosen.check.word()
        ),
        at,
    )?;
    Ok(true)
}
