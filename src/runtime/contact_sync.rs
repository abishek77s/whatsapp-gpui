use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context as _, Result};
use prost::Message;
use std::sync::mpsc::Sender;
use wa_rs::{
    request::{InfoQuery, InfoQueryType},
    traits::Backend,
    wa_rs_proto::whatsapp as wa,
    Client, Jid,
};
use wa_rs_binary::{
    builder::NodeBuilder,
    jid::SERVER_JID,
    node::{Node, NodeContent},
};
use wa_rs_core::appstate::{
    collect_key_ids_from_patch_list, expand_app_state_keys,
    hash::HashState,
    patch_decode::{parse_patch_list, PatchList, WAPatchName},
    process_patch, process_snapshot, AppStateError, ExpandedAppStateKeys, Mutation,
};

use super::{
    contact_names::{contact_name_update_from_parts, debug_jids, CONTACT_LOG_TARGET},
    AppEvent,
};

const APP_STATE_COLLECTIONS: [WAPatchName; 5] = [
    WAPatchName::CriticalBlock,
    WAPatchName::CriticalUnblockLow,
    WAPatchName::RegularLow,
    WAPatchName::RegularHigh,
    WAPatchName::Regular,
];

pub(super) async fn sync_contact_names(
    client: &Client,
    backend: Arc<dyn Backend>,
    sender: &Sender<AppEvent>,
) -> Result<(usize, usize)> {
    client
        .wait_for_connected(Duration::from_secs(30))
        .await
        .context("WhatsApp is not connected")?;

    log::debug!(
        target: CONTACT_LOG_TARGET,
        "starting contact-name app-state snapshot sync collections={}",
        APP_STATE_COLLECTIONS.len(),
    );

    let mut emitted_names = 0;
    let mut synced_collections = 0;

    for collection in APP_STATE_COLLECTIONS {
        match sync_contact_collection(client, backend.as_ref(), collection, sender).await {
            Ok(count) => {
                emitted_names += count;
                synced_collections += 1;
            }
            Err(error) => {
                log::warn!(
                    target: CONTACT_LOG_TARGET,
                    "contact-name app-state sync failed for collection={}: {error:#}",
                    collection.as_str(),
                );
            }
        }
    }

    log::debug!(
        target: CONTACT_LOG_TARGET,
        "finished contact-name app-state snapshot sync synced_collections={} emitted_names={}",
        synced_collections,
        emitted_names,
    );

    Ok((emitted_names, synced_collections))
}

async fn sync_contact_collection(
    client: &Client,
    backend: &dyn Backend,
    collection: WAPatchName,
    sender: &Sender<AppEvent>,
) -> Result<usize> {
    log::debug!(
        target: CONTACT_LOG_TARGET,
        "requesting app-state snapshot collection={}",
        collection.as_str(),
    );

    let response = client
        .send_iq(app_state_snapshot_query(collection))
        .await
        .with_context(|| {
            format!(
                "failed to fetch app-state collection {}",
                collection.as_str()
            )
        })?;

    let (mut patch_list, pre_downloaded) =
        predownload_app_state_blobs(client, collection, &response).await?;
    inflate_external_app_state_blobs(collection, &mut patch_list, &pre_downloaded)?;

    let mutations = match decode_patch_list_read_only(backend, collection, &patch_list, true).await
    {
        Ok(mutations) => mutations,
        Err(error) => {
            log::warn!(
                target: CONTACT_LOG_TARGET,
                "validated contact-name app-state decode failed collection={}: {error:#}; retrying read-only decode without MAC validation",
                collection.as_str(),
            );
            decode_patch_list_read_only(backend, collection, &patch_list, false)
                .await
                .with_context(|| {
                    format!(
                        "failed to decode app-state collection {} without MAC validation",
                        collection.as_str()
                    )
                })?
        }
    };

    let mutation_count = mutations.len();
    let mut contact_mutations = 0;
    let mut emitted_names = 0;
    for mutation in mutations {
        if mutation.operation != wa::syncd_mutation::SyncdOperation::Set {
            continue;
        }
        if mutation.index.first().map(String::as_str) != Some("contact") {
            continue;
        }

        contact_mutations += 1;
        let action = mutation
            .action_value
            .as_ref()
            .and_then(|value| value.contact_action.as_ref());
        let index_jid = mutation.index.get(1).map(String::as_str);

        let Some(action) = action else {
            log::debug!(
                target: CONTACT_LOG_TARGET,
                "ignored contact mutation without contact_action collection={} index_len={}",
                collection.as_str(),
                mutation.index.len(),
            );
            continue;
        };

        if let Some(update) = contact_name_update_from_parts(index_jid, action) {
            log::debug!(
                target: CONTACT_LOG_TARGET,
                "emitting contact name update from snapshot collection={} name_chars={} jids={}",
                collection.as_str(),
                update.name.chars().count(),
                debug_jids(&update.jids),
            );
            let _ = sender.send(AppEvent::ContactName(update));
            emitted_names += 1;
        } else {
            log::debug!(
                target: CONTACT_LOG_TARGET,
                "ignored contact mutation without usable saved name collection={} index_len={}",
                collection.as_str(),
                mutation.index.len(),
            );
        }
    }

    log::debug!(
        target: CONTACT_LOG_TARGET,
        "decoded app-state collection={} patches={} mutations={} contact_mutations={} emitted_names={} has_more_patches={}",
        collection.as_str(),
        patch_list.patches.len(),
        mutation_count,
        contact_mutations,
        emitted_names,
        patch_list.has_more_patches,
    );

    Ok(emitted_names)
}

fn app_state_snapshot_query(collection: WAPatchName) -> InfoQuery<'static> {
    let collection_node = NodeBuilder::new("collection")
        .attr("name", collection.as_str())
        .attr("return_snapshot", "true")
        .build();
    let sync_node = NodeBuilder::new("sync").children([collection_node]).build();

    InfoQuery {
        namespace: "w:sync:app:state",
        query_type: InfoQueryType::Set,
        to: Jid::new("", SERVER_JID),
        target: None,
        id: None,
        content: Some(NodeContent::Nodes(vec![sync_node])),
        timeout: None,
    }
}

async fn predownload_app_state_blobs(
    client: &Client,
    collection: WAPatchName,
    response: &Node,
) -> Result<(PatchList, HashMap<String, Vec<u8>>)> {
    let patch_list = parse_patch_list(response).with_context(|| {
        format!(
            "failed to parse app-state collection {}",
            collection.as_str()
        )
    })?;

    log::debug!(
        target: CONTACT_LOG_TARGET,
        "parsed app-state collection={} snapshot_ref={} patches={} has_more_patches={}",
        collection.as_str(),
        patch_list.snapshot_ref.is_some(),
        patch_list.patches.len(),
        patch_list.has_more_patches,
    );

    let mut blobs = HashMap::new();

    if let Some(snapshot_ref) = patch_list.snapshot_ref.as_ref() {
        download_blob(client, collection, "snapshot", snapshot_ref, &mut blobs).await?;
    }

    for patch in &patch_list.patches {
        if let Some(external_mutations) = patch.external_mutations.as_ref() {
            download_blob(
                client,
                collection,
                "patch_mutations",
                external_mutations,
                &mut blobs,
            )
            .await?;
        }
    }

    Ok((patch_list, blobs))
}

fn inflate_external_app_state_blobs(
    collection: WAPatchName,
    patch_list: &mut PatchList,
    blobs: &HashMap<String, Vec<u8>>,
) -> Result<()> {
    if patch_list.snapshot.is_none() {
        if let Some(snapshot_ref) = patch_list.snapshot_ref.as_ref() {
            let bytes = blob_bytes(snapshot_ref, blobs, "snapshot")?;
            let snapshot = wa::SyncdSnapshot::decode(bytes).with_context(|| {
                format!(
                    "failed to decode app-state snapshot blob collection={}",
                    collection.as_str()
                )
            })?;
            log::debug!(
                target: CONTACT_LOG_TARGET,
                "inflated app-state snapshot collection={} records={} bytes={}",
                collection.as_str(),
                snapshot.records.len(),
                bytes.len(),
            );
            patch_list.snapshot = Some(snapshot);
        } else {
            log::debug!(
                target: CONTACT_LOG_TARGET,
                "app-state collection={} did not include a snapshot reference",
                collection.as_str(),
            );
        }
    }

    for patch in &mut patch_list.patches {
        let Some(external_mutations) = patch.external_mutations.as_ref() else {
            continue;
        };
        let bytes = blob_bytes(external_mutations, blobs, "patch mutations")?;
        let mutations = wa::SyncdMutations::decode(bytes).with_context(|| {
            format!(
                "failed to decode app-state patch mutation blob collection={}",
                collection.as_str()
            )
        })?;
        let patch_version = patch
            .version
            .as_ref()
            .and_then(|version| version.version)
            .unwrap_or(0);
        log::debug!(
            target: CONTACT_LOG_TARGET,
            "inflated app-state patch collection={} version={} mutations={} bytes={}",
            collection.as_str(),
            patch_version,
            mutations.mutations.len(),
            bytes.len(),
        );
        patch.mutations = mutations.mutations;
    }

    Ok(())
}

async fn decode_patch_list_read_only(
    backend: &dyn Backend,
    collection: WAPatchName,
    patch_list: &PatchList,
    validate_macs: bool,
) -> Result<Vec<Mutation>> {
    let key_cache = load_app_state_keys(backend, collection, patch_list).await?;
    let mut state = HashState::default();
    let mut mutation_macs: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
    let mut mutations = Vec::new();

    if let Some(snapshot) = patch_list.snapshot.as_ref() {
        let mut snapshot_state = HashState::default();
        let result = process_snapshot(
            snapshot,
            &mut snapshot_state,
            |key_id| cached_app_state_key(&key_cache, key_id),
            validate_macs,
            collection.as_str(),
        )
        .with_context(|| {
            format!(
                "failed to process app-state snapshot collection={}",
                collection.as_str()
            )
        })?;
        state = result.state;
        for mutation_mac in result.mutation_macs {
            mutation_macs.insert(mutation_mac.index_mac, mutation_mac.value_mac);
        }
        log::debug!(
            target: CONTACT_LOG_TARGET,
            "read-only decoded app-state snapshot collection={} mutations={} version={} validate_macs={}",
            collection.as_str(),
            result.mutations.len(),
            state.version,
            validate_macs,
        );
        mutations.extend(result.mutations);
    }

    for patch in &patch_list.patches {
        let patch_version = patch
            .version
            .as_ref()
            .and_then(|version| version.version)
            .unwrap_or(0);
        let result = process_patch(
            patch,
            &mut state,
            |key_id| cached_app_state_key(&key_cache, key_id),
            |index_mac| Ok(mutation_macs.get(index_mac).cloned()),
            validate_macs,
            collection.as_str(),
        )
        .with_context(|| {
            format!(
                "failed to process app-state patch collection={} version={}",
                collection.as_str(),
                patch_version,
            )
        })?;

        for index_mac in result.removed_index_macs {
            mutation_macs.remove(&index_mac);
        }
        for mutation_mac in result.added_macs {
            mutation_macs.insert(mutation_mac.index_mac, mutation_mac.value_mac);
        }
        log::debug!(
            target: CONTACT_LOG_TARGET,
            "read-only decoded app-state patch collection={} version={} mutations={} validate_macs={}",
            collection.as_str(),
            patch_version,
            result.mutations.len(),
            validate_macs,
        );
        mutations.extend(result.mutations);
    }

    Ok(mutations)
}

async fn load_app_state_keys(
    backend: &dyn Backend,
    collection: WAPatchName,
    patch_list: &PatchList,
) -> Result<HashMap<Vec<u8>, ExpandedAppStateKeys>> {
    let key_ids =
        collect_key_ids_from_patch_list(patch_list.snapshot.as_ref(), &patch_list.patches);
    let mut key_cache = HashMap::new();
    for key_id in key_ids {
        if key_cache.contains_key(&key_id) {
            continue;
        }
        let key = backend
            .get_sync_key(&key_id)
            .await
            .with_context(|| {
                format!(
                    "failed to load app-state key collection={} key_id_len={}",
                    collection.as_str(),
                    key_id.len(),
                )
            })?
            .with_context(|| {
                format!(
                    "missing app-state key collection={} key_id_len={}",
                    collection.as_str(),
                    key_id.len(),
                )
            })?;
        key_cache.insert(key_id, expand_app_state_keys(&key.key_data));
    }
    log::debug!(
        target: CONTACT_LOG_TARGET,
        "loaded app-state keys collection={} key_count={}",
        collection.as_str(),
        key_cache.len(),
    );
    Ok(key_cache)
}

fn cached_app_state_key(
    key_cache: &HashMap<Vec<u8>, ExpandedAppStateKeys>,
    key_id: &[u8],
) -> std::result::Result<ExpandedAppStateKeys, AppStateError> {
    key_cache
        .get(key_id)
        .cloned()
        .ok_or(AppStateError::KeyNotFound)
}

fn blob_bytes<'a>(
    blob: &wa::ExternalBlobReference,
    blobs: &'a HashMap<String, Vec<u8>>,
    kind: &str,
) -> Result<&'a [u8]> {
    let path = blob
        .direct_path
        .as_deref()
        .with_context(|| format!("app-state {kind} blob missing direct path"))?;
    blobs
        .get(path)
        .map(Vec::as_slice)
        .with_context(|| format!("app-state {kind} blob was not pre-downloaded: {path}"))
}

async fn download_blob(
    client: &Client,
    collection: WAPatchName,
    kind: &str,
    blob: &wa::ExternalBlobReference,
    blobs: &mut HashMap<String, Vec<u8>>,
) -> Result<()> {
    let path = blob
        .direct_path
        .clone()
        .context("app-state blob missing direct path")?;
    if blobs.contains_key(&path) {
        return Ok(());
    }

    let bytes = client
        .download(blob)
        .await
        .with_context(|| format!("failed to download app-state {kind} blob"))?;
    log::debug!(
        target: CONTACT_LOG_TARGET,
        "downloaded app-state blob collection={} kind={} bytes={}",
        collection.as_str(),
        kind,
        bytes.len(),
    );
    blobs.insert(path, bytes);
    Ok(())
}
