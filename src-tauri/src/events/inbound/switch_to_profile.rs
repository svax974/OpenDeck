//! The Stream Deck SDK `switchToProfile` event.
//!
//! On the Elgato software, a plugin may switch a device to a profile it bundles (declared in its
//! manifest's `Profiles`), optionally at a given zero-based page. OpenDeck does not import bundled
//! profiles, so a request is mapped onto the profiles the user keeps for that device:
//!
//! - the bundled profile `profiles/StarDeck MK2` maps to the OpenDeck profile folder `StarDeck MK2`;
//! - page `n` maps to the profile in that folder whose name starts with the number `n`
//!   (e.g. `StarDeck MK2/0 PILOT`, `StarDeck MK2/1 SHIP`);
//! - without a page, or for a single-page profile, a plain profile named `StarDeck MK2` is used.
//!
//! A request for a profile the plugin does not declare, for an unknown device, or with no matching
//! OpenDeck profile changes nothing.

use serde::Deserialize;

#[derive(Deserialize)]
pub struct SwitchToProfilePayload {
	pub profile: String,
	pub page: Option<u32>,
}

#[derive(Deserialize)]
pub struct SwitchToProfileEvent {
	pub device: String,
	pub payload: SwitchToProfilePayload,
}

/// The OpenDeck profile folder a bundled profile name maps to: its last path component, without a
/// `.streamDeckProfile` extension. `None` for an empty name (the SDK's "previous profile").
pub fn profile_folder(requested: &str) -> Option<&str> {
	let name = requested.trim().rsplit(['/', '\\']).next().unwrap_or_default();
	let name = name.strip_suffix(".streamDeckProfile").unwrap_or(name).trim();
	(!name.is_empty()).then_some(name)
}

/// Whether `requested` names one of the profiles a plugin declares in its manifest.
pub fn declares_profile(declared: &[String], requested: &str) -> bool {
	let Some(wanted) = profile_folder(requested) else { return false };
	declared.iter().any(|name| profile_folder(name) == Some(wanted))
}

/// The page number a profile name inside a folder starts with, e.g. `3` for `3 MINE`.
fn leading_page(name: &str) -> Option<u32> {
	let digits: String = name.chars().take_while(char::is_ascii_digit).collect();
	let rest = &name[digits.len()..];
	if rest.is_empty() || rest.starts_with([' ', '-', '_', '.']) { digits.parse().ok() } else { None }
}

/// The OpenDeck profile to select for `folder` at `page`, among the device's `available` profiles.
pub fn resolve_switch_target(available: &[String], folder: &str, page: Option<u32>) -> Option<String> {
	let mut sorted: Vec<&String> = available.iter().collect();
	sorted.sort();
	sorted.dedup();
	let prefix = format!("{folder}/");
	let in_folder = || sorted.iter().filter_map(|id| id.strip_prefix(&prefix).map(|leaf| (*id, leaf)));
	let wanted_page = page.unwrap_or(0);
	if let Some((id, _)) = in_folder().find(|(_, leaf)| leading_page(leaf) == Some(wanted_page)) {
		return Some(id.clone());
	}
	if page.unwrap_or(0) == 0 && sorted.iter().any(|id| id.as_str() == folder) {
		return Some(folder.to_owned());
	}
	None
}

/// Handle `switchToProfile` from the plugin `uuid`.
pub async fn switch_to_profile(uuid: &str, event: SwitchToProfileEvent) -> Result<(), anyhow::Error> {
	let requested = &event.payload.profile;
	let declared: Vec<String> = match crate::plugins::manifest::read_manifest(&crate::shared::config_dir().join("plugins").join(uuid)) {
		Ok(manifest) => manifest.profiles.into_iter().map(|profile| profile.name).collect(),
		Err(_) => Vec::new(),
	};
	if !declares_profile(&declared, requested) {
		log::warn!("switchToProfile: plugin {uuid} does not declare profile {requested:?}; ignored");
		return Ok(());
	}
	if !crate::shared::DEVICES.contains_key(&event.device) {
		log::debug!("switchToProfile: unknown device {}; ignored", event.device);
		return Ok(());
	}
	let folder = profile_folder(requested).unwrap_or_default();
	let available = crate::store::profiles::get_device_profiles(&event.device)?;
	let Some(target) = resolve_switch_target(&available, folder, event.payload.page) else {
		log::info!("switchToProfile: no profile {folder:?} page {:?} on device {}; nothing to switch", event.payload.page, event.device);
		return Ok(());
	};
	log::info!("switchToProfile: plugin {uuid} switches device {} to profile {target:?}", event.device);
	super::misc::switch_profile(super::misc::SwitchProfileEvent::new(event.device, target)).await
}

#[cfg(test)]
mod tests {
	use super::*;

	fn ids(names: &[&str]) -> Vec<String> {
		names.iter().map(|name| (*name).to_owned()).collect()
	}

	#[test]
	fn profile_folder_takes_the_last_path_component() {
		assert_eq!(profile_folder("profiles/StarDeck MK2"), Some("StarDeck MK2"));
		assert_eq!(profile_folder("profiles\\StarDeck MK2.streamDeckProfile"), Some("StarDeck MK2"));
		assert_eq!(profile_folder("Solo"), Some("Solo"));
		assert_eq!(profile_folder("  "), None);
		assert_eq!(profile_folder(""), None);
	}

	#[test]
	fn only_declared_profiles_are_accepted() {
		let declared = ids(&["profiles/StarDeck MK2", "profiles/StarDeck XL"]);
		assert!(declares_profile(&declared, "profiles/StarDeck MK2"));
		assert!(declares_profile(&declared, "StarDeck XL"));
		assert!(!declares_profile(&declared, "profiles/Default"));
		assert!(!declares_profile(&declared, ""));
		assert!(!declares_profile(&[], "profiles/StarDeck MK2"));
	}

	#[test]
	fn page_selects_the_numbered_profile_in_the_folder() {
		let available = ids(&["Default", "StarDeck MK2/0 PILOT", "StarDeck MK2/1 SHIP", "StarDeck MK2/10 EXTRA", "StarDeck MK2/2 SELF"]);
		assert_eq!(resolve_switch_target(&available, "StarDeck MK2", Some(1)).as_deref(), Some("StarDeck MK2/1 SHIP"));
		assert_eq!(resolve_switch_target(&available, "StarDeck MK2", Some(10)).as_deref(), Some("StarDeck MK2/10 EXTRA"));
		assert_eq!(resolve_switch_target(&available, "StarDeck MK2", None).as_deref(), Some("StarDeck MK2/0 PILOT"));
		assert_eq!(resolve_switch_target(&available, "StarDeck MK2", Some(7)), None);
	}

	#[test]
	fn a_number_must_stand_alone_at_the_start() {
		let available = ids(&["P/12abc", "P/1", "P/2-two", "P/3_three"]);
		assert_eq!(resolve_switch_target(&available, "P", Some(12)), None);
		assert_eq!(resolve_switch_target(&available, "P", Some(1)).as_deref(), Some("P/1"));
		assert_eq!(resolve_switch_target(&available, "P", Some(2)).as_deref(), Some("P/2-two"));
		assert_eq!(resolve_switch_target(&available, "P", Some(3)).as_deref(), Some("P/3_three"));
	}

	#[test]
	fn a_plain_profile_serves_page_zero_only() {
		let available = ids(&["Default", "Solo"]);
		assert_eq!(resolve_switch_target(&available, "Solo", None).as_deref(), Some("Solo"));
		assert_eq!(resolve_switch_target(&available, "Solo", Some(0)).as_deref(), Some("Solo"));
		assert_eq!(resolve_switch_target(&available, "Solo", Some(1)), None);
		assert_eq!(resolve_switch_target(&available, "Missing", None), None);
	}

	#[test]
	fn duplicate_entries_from_backup_files_do_not_matter() {
		let available = ids(&["F/0 A", "F/0 A", "F/1 B"]);
		assert_eq!(resolve_switch_target(&available, "F", Some(0)).as_deref(), Some("F/0 A"));
	}

	#[test]
	fn the_sdk_event_decodes() {
		let raw = r#"{"event":"switchToProfile","context":"com.example.sdPlugin","device":"dev1","payload":{"profile":"profiles/StarDeck MK2","page":3}}"#;
		let event: SwitchToProfileEvent = serde_json::from_str(raw).unwrap();
		assert_eq!(event.device, "dev1");
		assert_eq!(event.payload.profile, "profiles/StarDeck MK2");
		assert_eq!(event.payload.page, Some(3));
		let no_page: SwitchToProfileEvent = serde_json::from_str(r#"{"device":"d","payload":{"profile":"x"}}"#).unwrap();
		assert_eq!(no_page.payload.page, None);
	}

	#[test]
	fn the_inbound_dispatcher_routes_the_sdk_event_here() {
		let raw = r#"{"event":"switchToProfile","context":"com.example.sdPlugin","device":"dev1","payload":{"profile":"profiles/P","page":0}}"#;
		let decoded: super::super::InboundEventType = serde_json::from_str(raw).unwrap();
		assert!(matches!(decoded, super::super::InboundEventType::SwitchToProfile(_)));
	}
}
