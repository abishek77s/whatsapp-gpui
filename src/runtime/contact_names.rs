use wa_rs::{types::events::ContactUpdate, Jid};

use crate::model::ContactNameUpdate;

pub(super) const CONTACT_LOG_TARGET: &str = "whatsapp_text_viewer::contact_names";

pub(super) fn contact_name_update_from_event(update: ContactUpdate) -> Option<ContactNameUpdate> {
    let index_jid = update.jid.to_non_ad().to_string();
    contact_name_update_from_parts(Some(index_jid.as_str()), &update.action)
}

pub(super) fn contact_name_update_from_parts(
    index_jid: Option<&str>,
    action: &wa_rs::wa_rs_proto::whatsapp::sync_action_value::ContactAction,
) -> Option<ContactNameUpdate> {
    let name = action
        .full_name
        .as_deref()
        .and_then(non_empty_trimmed)
        .or_else(|| action.first_name.as_deref().and_then(non_empty_trimmed))?;

    let mut jids = Vec::new();
    if let Some(jid) = index_jid {
        push_contact_jid(&mut jids, jid);
    }
    if let Some(pn_jid) = action.pn_jid.as_deref() {
        push_contact_jid(&mut jids, pn_jid);
    }
    if let Some(lid_jid) = action.lid_jid.as_deref() {
        push_contact_jid(&mut jids, lid_jid);
    }

    if jids.is_empty() {
        None
    } else {
        Some(ContactNameUpdate { jids, name })
    }
}

pub(super) fn debug_jids(jids: &[String]) -> String {
    jids.iter()
        .map(|jid| debug_jid(jid))
        .collect::<Vec<_>>()
        .join(",")
}

fn push_contact_jid(jids: &mut Vec<String>, jid: &str) {
    let jid = normalized_contact_jid(jid);
    if jid.is_empty() || !jid.contains('@') || jids.iter().any(|existing| existing == &jid) {
        return;
    }
    jids.push(jid);
}

fn normalized_contact_jid(jid: &str) -> String {
    let jid = jid.trim();
    jid.parse::<Jid>()
        .map(|jid| jid.to_non_ad().to_string())
        .unwrap_or_else(|_| jid.to_string())
}

fn non_empty_trimmed(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn debug_jid(jid: &str) -> String {
    let Some((user, server)) = jid.split_once('@') else {
        return "<invalid>".to_string();
    };
    let suffix_len = user.len().min(4);
    let suffix = &user[user.len() - suffix_len..];
    format!("...{suffix}@{server}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_name_update_prefers_full_name_and_includes_aliases() {
        let update = contact_name_update_from_parts(
            Some("123:4@s.whatsapp.net"),
            &wa_rs::wa_rs_proto::whatsapp::sync_action_value::ContactAction {
                full_name: Some(" Ada Lovelace ".to_string()),
                first_name: Some("Ada".to_string()),
                pn_jid: Some("123@s.whatsapp.net".to_string()),
                lid_jid: Some("456@lid".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(update.name, "Ada Lovelace");
        assert_eq!(
            update.jids,
            vec!["123@s.whatsapp.net".to_string(), "456@lid".to_string()]
        );
    }

    #[test]
    fn contact_name_update_falls_back_to_first_name() {
        let update = contact_name_update_from_parts(
            Some("123@s.whatsapp.net"),
            &wa_rs::wa_rs_proto::whatsapp::sync_action_value::ContactAction {
                first_name: Some(" Ada ".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(update.name, "Ada");
    }
}
