use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serialtool_core::diagnostics::FeedbackCategory;
use serialtool_platform::local_drafts;

use super::SupportFlyoutState;

// Only these six fields can reach disk. Never serialize SupportFlyoutState,
// attachment paths, the configured service, or consent flags.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Texts {
    log_title: String,
    log_desc: String,
    fb_title: String,
    fb_desc: String,
    fb_expected: String,
    fb_category: FeedbackCategory,
}

impl Texts {
    fn empty(&self) -> bool {
        self.log_title.is_empty()
            && self.log_desc.is_empty()
            && self.fb_title.is_empty()
            && self.fb_desc.is_empty()
            && self.fb_expected.is_empty()
            && self.fb_category == FeedbackCategory::FeatureSuggestion
    }
}

#[derive(Default)]
pub(super) struct DraftStore {
    path: Option<PathBuf>,
    last: Option<Texts>,
    dirty: bool,
    pub(super) revision: [u64; 2],
}

impl SupportFlyoutState {
    pub fn restore_drafts(&mut self, config_dir: &Path) {
        let path = config_dir.join("support-drafts.dat");
        let result = local_drafts::load(&path).and_then(|bytes| {
            bytes
                .map(|b| serde_json::from_slice::<Texts>(&b))
                .transpose()
                .map_err(Into::into)
        });
        match result {
            Ok(Some(t)) => {
                if !t.log_title.is_empty() || !t.log_desc.is_empty() {
                    // A restored draft carries no permission to attach even new app/crash logs.
                    self.include_app_logs = false;
                    self.include_crash_logs = false;
                }
                self.log_title = t.log_title;
                self.log_desc = t.log_desc;
                self.fb_title = t.fb_title;
                self.fb_desc = t.fb_desc;
                self.fb_expected = t.fb_expected;
                self.fb_category = t.fb_category;
            }
            Ok(None) => {}
            Err(_) => {
                // A portable installation may have been opened by another user.
                self.status_banner = Some((
                    "无法读取本机草稿，本次不会覆盖原文件。请先复制新内容。".into(),
                    true,
                ));
                return;
            }
        }
        self.drafts.path = Some(path);
        self.drafts.last = Some(self.texts());
    }

    fn texts(&self) -> Texts {
        Texts {
            log_title: self.log_title.clone(),
            log_desc: self.log_desc.clone(),
            fb_title: self.fb_title.clone(),
            fb_desc: self.fb_desc.clone(),
            fb_expected: self.fb_expected.clone(),
            fb_category: self.fb_category,
        }
    }

    // Called after rendering edits and after processing a reply, even when
    // the panel is closed. A change followed by undo is also a new revision.
    pub fn sync_drafts(&mut self) {
        let store = &mut self.drafts;
        let log_changed = store
            .last
            .as_ref()
            .is_none_or(|t| self.log_title != t.log_title || self.log_desc != t.log_desc);
        let feedback_changed = store.last.as_ref().is_none_or(|t| {
            self.fb_title != t.fb_title
                || self.fb_desc != t.fb_desc
                || self.fb_expected != t.fb_expected
                || self.fb_category != t.fb_category
        });
        if log_changed || feedback_changed {
            store.revision[0] += u64::from(log_changed);
            store.revision[1] += u64::from(feedback_changed);
            store.dirty = true;
            self.drafts.last = Some(self.texts());
        }
        self.flush_drafts();
    }

    fn flush_drafts(&mut self) {
        let store = &mut self.drafts;
        let (Some(path), Some(texts)) = (&store.path, &store.last) else {
            return;
        };
        if !store.dirty {
            return;
        }
        let saved = if texts.empty() {
            local_drafts::store(path, None)
        } else {
            serde_json::to_vec(texts)
                .map_err(std::io::Error::from)
                .and_then(|data| local_drafts::store(path, Some(&data)))
        };
        store.dirty = saved.is_err();
        if store.dirty {
            self.status_banner = Some((
                "无法更新本机草稿，退出前请复制内容并检查配置目录权限。".into(),
                true,
            ));
        }
    }
}
