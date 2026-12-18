//! Opening apps and links the way the Finder and the Dock do (NSWorkspace). A name is matched
//! against installed app bundles (their file names and the names macOS shows, localized), or taken
//! as a bundle identifier; paths, links and command lines are refused, so a name can never carry
//! a command.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use aeris_platform::PlatformError;
use aeris_platform::apps::best_match;
use block2::RcBlock;
use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
use objc2_foundation::{NSError, NSFileManager, NSString, NSURL};

use crate::launch_rules::{
    AppBundle, MAX_APPS, app_dirs, check_app_name, check_url, is_bundle_id, launch_error,
    scan_bundles,
};

const APPS_TTL: Duration = Duration::from_secs(120);
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(crate) struct Launcher {
    apps: Mutex<Option<(Instant, Vec<AppBundle>)>>,
}

/// Installed bundles under their file names plus the (localized) names macOS shows.
fn enumerate_apps() -> Vec<AppBundle> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let bundles = scan_bundles(&app_dirs(home.as_deref()), MAX_APPS);
    let manager = NSFileManager::defaultManager();
    let mut all = Vec::with_capacity(bundles.len() * 2);
    for bundle in bundles {
        if let Some(path) = bundle.path.to_str() {
            let shown = manager
                .displayNameAtPath(&NSString::from_str(path))
                .to_string();
            let shown = shown
                .strip_suffix(".app")
                .unwrap_or(&shown)
                .trim()
                .to_string();
            if !shown.is_empty() && !shown.eq_ignore_ascii_case(&bundle.name) {
                all.push(AppBundle {
                    name: shown,
                    path: bundle.path.clone(),
                });
            }
        }
        all.push(bundle);
    }
    all
}

/// Launch (or bring forward) the app at `url`; answers its pid.
fn open_app_url(url: &NSURL) -> Result<Option<u32>, PlatformError> {
    let (tx, rx) = mpsc::sync_channel::<Result<Option<u32>, String>>(1);
    let handler = RcBlock::new(move |app: *mut NSRunningApplication, error: *mut NSError| {
        // SAFETY: the completion handler receives either a running app or an error, both valid
        // (or null) for the duration of the call.
        let (app, error) = unsafe { (app.as_ref(), error.as_ref()) };
        let result = match (app, error) {
            (_, Some(e)) => Err(e.localizedDescription().to_string()),
            (Some(app), None) => Ok(u32::try_from(app.processIdentifier()).ok()),
            (None, None) => Ok(None),
        };
        let _ = tx.try_send(result);
    });
    let configuration = NSWorkspaceOpenConfiguration::configuration();
    configuration.setActivates(true);
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        url,
        &configuration,
        Some(&handler),
    );
    match rx.recv_timeout(LAUNCH_TIMEOUT) {
        Ok(Ok(pid)) => Ok(pid),
        Ok(Err(message)) => Err(launch_error(format!(
            "macOS could not open the app: {message}"
        ))),
        Err(_) => Err(launch_error("the app did not start in time")),
    }
}

fn path_url(path: &Path) -> Result<objc2::rc::Retained<NSURL>, PlatformError> {
    let text = path
        .to_str()
        .ok_or_else(|| launch_error("the app's location is not valid text"))?;
    Ok(NSURL::fileURLWithPath(&NSString::from_str(text)))
}

impl Launcher {
    fn installed_apps(&self) -> Vec<AppBundle> {
        if let Ok(cache) = self.apps.lock()
            && let Some((at, apps)) = cache.as_ref()
            && at.elapsed() < APPS_TTL
        {
            return apps.clone();
        }
        let apps = enumerate_apps();
        if let Ok(mut cache) = self.apps.lock() {
            *cache = Some((Instant::now(), apps.clone()));
        }
        apps
    }

    pub(crate) fn open_app(&self, name: &str) -> Result<Option<u32>, PlatformError> {
        let name = check_app_name(name)?;
        if is_bundle_id(name)
            && let Some(url) = NSWorkspace::sharedWorkspace()
                .URLForApplicationWithBundleIdentifier(&NSString::from_str(name))
        {
            return open_app_url(&url);
        }
        let apps = self.installed_apps();
        let entry = best_match(&apps, |a| a.name.as_str(), name)
            .ok_or_else(|| launch_error(format!("no installed app is called '{name}'")))?;
        let url = path_url(&entry.path)?;
        open_app_url(&url)
    }

    pub(crate) fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        let url = check_url(url)?;
        let ns_url = NSURL::URLWithString(&NSString::from_str(url))
            .ok_or_else(|| launch_error("the link is not valid"))?;
        if NSWorkspace::sharedWorkspace().openURL(&ns_url) {
            Ok(())
        } else {
            Err(launch_error("macOS could not open the link"))
        }
    }
}
