//! Resolve the user's choices once. Only this list drives the Markdown, ZIP
//! entries and multipart metadata. Never substitute a new file for a missing one.
use super::*;
use std::collections::HashSet;

pub struct DiagnosticSelection {
    pub draft: LogSubmissionDraft,
    pub files: Vec<DiagnosticLogFileItem>,
}

impl DiagnosticLogInventory {
    pub fn select(&self, draft: &LogSubmissionDraft) -> DiagnosticSelection {
        let mut files = Vec::new();
        if draft.include_app_logs {
            files.extend_from_slice(&self.app_logs);
        }
        if draft.include_crash_logs {
            files.extend_from_slice(&self.crash_logs);
        }
        if draft.include_crash_dumps {
            files.extend_from_slice(&self.crash_dumps);
        }
        if draft.include_session_logs {
            files.extend(
                self.session_logs
                    .iter()
                    .filter(|item| {
                        draft
                            .selected_session_log_paths
                            .iter()
                            .any(|p| p == &item.file_path)
                    })
                    .cloned(),
            );
        }
        let mut effective = draft.clone();
        effective.include_app_logs = false;
        effective.include_crash_logs = false;
        effective.include_crash_dumps = false;
        effective.selected_session_log_paths.clear();
        for item in &files {
            match item.kind {
                DiagnosticLogKind::AppLog => effective.include_app_logs = true,
                DiagnosticLogKind::CrashLog | DiagnosticLogKind::SessionMarker => {
                    effective.include_crash_logs = true
                }
                DiagnosticLogKind::CrashDump => effective.include_crash_dumps = true,
                DiagnosticLogKind::SerialSessionLog => effective
                    .selected_session_log_paths
                    .push(item.file_path.clone()),
            }
        }
        effective.include_session_logs = !effective.selected_session_log_paths.is_empty();
        DiagnosticSelection {
            draft: effective,
            files,
        }
    }

    pub(super) fn prepare_names(&mut self, opts: &PrivacyRedactionOptions) {
        let mut names = HashSet::new();
        for items in [
            &mut self.app_logs,
            &mut self.crash_logs,
            &mut self.crash_dumps,
            &mut self.session_logs,
        ] {
            for (i, item) in items.iter_mut().enumerate() {
                // Don't expose raw paths or identifiers in either filenames or the manifest.
                let original = &item.file_name;
                let folder = item.archive_entry_path.split('/').next().unwrap_or("logs");
                let ext = if item.kind == DiagnosticLogKind::CrashDump {
                    "dmp"
                } else {
                    "log"
                };
                let sensitive = [opts.user_name.as_deref(), opts.machine_name.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|token| {
                        !token.is_empty() && original.to_lowercase().contains(&token.to_lowercase())
                    })
                    || PrivacyRedactor::redact(Some(original), Some(opts)) != *original;
                let mut name = if sensitive || original.contains(['\r', '\n', '`', '/', '\\']) {
                    format!("{folder}/log_{}.{ext}", i + 1)
                } else {
                    item.archive_entry_path.clone()
                };
                let mut suffix = 1;
                while !names.insert(name.to_lowercase()) {
                    name = format!("{folder}/log_{}_{suffix}.{ext}", i + 1);
                    suffix += 1;
                }
                item.archive_entry_path = name;
            }
        }
    }

    pub fn retain_readable(&mut self) {
        for items in [
            &mut self.app_logs,
            &mut self.crash_logs,
            &mut self.crash_dumps,
            &mut self.session_logs,
        ] {
            items.retain_mut(|f| {
                let Ok(meta) = fs::symlink_metadata(&f.file_path) else {
                    return false;
                };
                f.size_bytes = meta.len();
                meta.is_file() && File::open(&f.file_path).is_ok()
            });
        }
    }

    fn retain_approved(&mut self, approved: &Self) {
        for (current, shown) in [
            (&mut self.app_logs, &approved.app_logs),
            (&mut self.crash_logs, &approved.crash_logs),
            (&mut self.crash_dumps, &approved.crash_dumps),
            (&mut self.session_logs, &approved.session_logs),
        ] {
            *current = shown
                .iter()
                .filter_map(|a| {
                    let mut entry = current.iter().find(|f| f.file_path == a.file_path)?.clone();
                    entry.archive_entry_path.clone_from(&a.archive_entry_path);
                    Some(entry)
                })
                .collect();
        }
    }
}

impl DiagnosticSelection {
    pub fn summary(
        &self,
        env: &DiagnosticEnvironmentInfo,
        opts: &PrivacyRedactionOptions,
        zip: Option<&str>,
        standalone: bool,
    ) -> (String, usize) {
        let mut draft = self.draft.clone();
        if !standalone {
            draft.title.clear();
        }
        let (mut md, count) = DiagnosticReportBuilder::build_log_submission_markdown(
            &draft,
            env,
            None,
            None,
            zip,
            Some(opts),
        );
        md.push_str(&format!(
            "\n- 附件 {} 份，含摘要共 {} 个文件",
            self.files.len(),
            self.files.len() + 1
        ));
        for item in &self.files {
            md.push_str(&format!("\n  - `{}`", item.archive_entry_path));
        }
        (md, count)
    }

    pub(super) fn write_zip<W: Write + Seek>(
        &self,
        destination: W,
        env: &DiagnosticEnvironmentInfo,
        opts: &PrivacyRedactionOptions,
        name: Option<&str>,
    ) -> Result<(W, usize), String> {
        let (mut summary, mut redactions) = self.summary(env, opts, name, true);
        let mut zip = zip::ZipWriter::new(destination);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let mut app_tail = false;
        let mut crash_tail = false;
        for item in &self.files {
            let unreadable = || {
                format!(
                    "无法读取附件 {}，请刷新日志列表再试。",
                    item.archive_entry_path
                )
            };
            if !fs::symlink_metadata(&item.file_path).is_ok_and(|m| m.is_file()) {
                return Err(unreadable());
            }
            let raw = fs::read(&item.file_path).map_err(|_| unreadable())?;
            let data = if item.kind != DiagnosticLogKind::CrashDump && self.draft.redact_privacy {
                let mut text = String::from_utf8_lossy(&raw);
                // Previous releases recorded the absolute configuration directory on startup.
                if let Some(base) = opts
                    .base_directory
                    .as_deref()
                    .filter(|dir| Path::new(dir).is_absolute())
                {
                    let count = text.matches(base).count();
                    if count > 0 {
                        text = text.replace(base, "<config>").into();
                        redactions += count;
                    }
                }
                let red = PrivacyRedactor::redact_with_stats(Some(&text), Some(opts));
                redactions += red.replacement_count;
                red.text.into_bytes()
            } else {
                raw
            };
            let section = match item.kind {
                DiagnosticLogKind::AppLog if !app_tail => {
                    app_tail = true;
                    Some("最近运行日志摘要 (AppLog)")
                }
                DiagnosticLogKind::CrashLog if !crash_tail => {
                    crash_tail = true;
                    Some("最近崩溃 / 卡顿日志摘要")
                }
                _ => None,
            };
            // Excerpts belong only inside the ZIP. Take them from the already
            // redacted entry, not a second read of a potentially different file.
            if let Some(label) = section {
                let tail = String::from_utf8_lossy(&data[data.len().saturating_sub(262_144)..]);
                let text = DiagnosticReportBuilder::extract_log_tail(Some(&tail), 100, 8192);
                if !text.trim().is_empty() {
                    let fence = if text.contains("```") { "````" } else { "```" };
                    summary.push_str(&format!("\n\n## {label}\n{fence}text\n{text}\n{fence}"));
                }
            }
            zip.start_file(&item.archive_entry_path, options)
                .map_err(|e| e.to_string())?;
            zip.write_all(&data).map_err(|e| e.to_string())?;
        }
        zip.start_file("summary.md", options)
            .map_err(|e| e.to_string())?;
        zip.write_all(summary.as_bytes())
            .map_err(|e| e.to_string())?;
        Ok((zip.finish().map_err(|e| e.to_string())?, redactions))
    }
}

impl DiagnosticSupportService {
    pub fn with_inventory(mut self, shown: DiagnosticLogInventory) -> Self {
        self.approved = Some(shown);
        self
    }

    pub(super) fn resolve_selection(&self, draft: &LogSubmissionDraft) -> DiagnosticSelection {
        let mut inventory = self.scan_logs();
        if let Some(shown) = &self.approved {
            inventory.retain_approved(shown);
        }
        inventory.select(draft)
    }

    pub fn export_diagnostic_zip(
        &self,
        draft: &LogSubmissionDraft,
        env: &DiagnosticEnvironmentInfo,
        path: &Path,
    ) -> DiagnosticExportResult {
        let selection = self.resolve_selection(draft);
        let write = || -> Result<(usize, u64), String> {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
            let (_, redactions) = selection.write_zip(
                temp.as_file_mut(),
                env,
                &self.cfg.redaction_options,
                path.file_name().and_then(|p| p.to_str()),
            )?;
            let size = temp.as_file().metadata().map_err(|e| e.to_string())?.len();
            temp.persist(path).map_err(|e| e.to_string())?;
            Ok((redactions, size))
        };
        match write() {
            Ok((redaction_count, zip_size_bytes)) => DiagnosticExportResult {
                success: true,
                zip_path: Some(path.to_owned()),
                packaged_file_count: selection.files.len() + 1,
                zip_size_bytes,
                redaction_count,
                error_message: None,
            },
            Err(err) => DiagnosticExportResult {
                success: false,
                zip_path: None,
                packaged_file_count: 0,
                zip_size_bytes: 0,
                redaction_count: 0,
                error_message: Some(format!("导出诊断包失败：{err}")),
            },
        }
    }
}
