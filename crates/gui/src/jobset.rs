//! KiCad `.kicad_jobset` files: JSON load/save and bounded editing.
//!
//! The schema follows `common/jobs/jobset.cpp`. Unknown job types and their
//! settings objects are preserved so files created by newer KiCad versions
//! round-trip without data loss.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use uuid::Uuid;

/// Static description for one job type in KiCad's job registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JobTypeInfo {
    pub(crate) kind: &'static str,
    pub(crate) title: &'static str,
    pub(crate) source: &'static str,
    pub(crate) default_description: &'static str,
}

/// Common KiCad 10 job types shown in the Add Job chooser.
pub(crate) const JOB_TYPES: &[JobTypeInfo] = &[
    JobTypeInfo {
        kind: "pcb_drc",
        title: "PCB: Perform DRC",
        source: "PCB",
        default_description: "Perform DRC",
    },
    JobTypeInfo {
        kind: "pcb_export_gerbers",
        title: "PCB: Export Gerbers",
        source: "PCB",
        default_description: "Export Gerbers",
    },
    JobTypeInfo {
        kind: "pcb_export_drill",
        title: "PCB: Export Drill Data",
        source: "PCB",
        default_description: "Export Drill Data",
    },
    JobTypeInfo {
        kind: "pcb_export_pos",
        title: "PCB: Export Position Data",
        source: "PCB",
        default_description: "Export Position Data",
    },
    JobTypeInfo {
        kind: "pcb_export_pdf",
        title: "PCB: Export PDF",
        source: "PCB",
        default_description: "Export PDF",
    },
    JobTypeInfo {
        kind: "pcb_export_svg",
        title: "PCB: Export SVG",
        source: "PCB",
        default_description: "Export SVG",
    },
    JobTypeInfo {
        kind: "pcb_export_dxf",
        title: "PCB: Export DXF",
        source: "PCB",
        default_description: "Export DXF",
    },
    JobTypeInfo {
        kind: "pcb_export_ps",
        title: "PCB: Export Postscript",
        source: "PCB",
        default_description: "Export Postscript",
    },
    JobTypeInfo {
        kind: "pcb_export_3d",
        title: "PCB: Export 3D Model",
        source: "PCB",
        default_description: "Export 3D Model",
    },
    JobTypeInfo {
        kind: "pcb_export_gencad",
        title: "PCB: Export GenCAD",
        source: "PCB",
        default_description: "Export GenCAD",
    },
    JobTypeInfo {
        kind: "pcb_export_ipc2581",
        title: "PCB: Export IPC-2581",
        source: "PCB",
        default_description: "Export IPC-2581",
    },
    JobTypeInfo {
        kind: "pcb_export_ipcd356",
        title: "PCB: Export IPC-D-356",
        source: "PCB",
        default_description: "Export IPC-D-356",
    },
    JobTypeInfo {
        kind: "pcb_export_odb",
        title: "PCB: Export ODB++",
        source: "PCB",
        default_description: "Export ODB++",
    },
    JobTypeInfo {
        kind: "pcb_export_stats",
        title: "PCB: Export Board Statistics",
        source: "PCB",
        default_description: "Export Board Statistics",
    },
    JobTypeInfo {
        kind: "pcb_render",
        title: "PCB: Render",
        source: "PCB",
        default_description: "Render",
    },
    JobTypeInfo {
        kind: "sch_export_bom",
        title: "Schematic: Generate Bill of Materials",
        source: "SCH",
        default_description: "Generate Bill of Materials",
    },
    JobTypeInfo {
        kind: "sch_export_netlist",
        title: "Schematic: Export Netlist",
        source: "SCH",
        default_description: "Export Netlist",
    },
    JobTypeInfo {
        kind: "sch_export_plot_pdf",
        title: "Schematic: Export PDF",
        source: "SCH",
        default_description: "Export PDF",
    },
    JobTypeInfo {
        kind: "sch_export_plot_svg",
        title: "Schematic: Export SVG",
        source: "SCH",
        default_description: "Export SVG",
    },
    JobTypeInfo {
        kind: "sch_export_plot_dxf",
        title: "Schematic: Export DXF",
        source: "SCH",
        default_description: "Export DXF",
    },
    JobTypeInfo {
        kind: "sch_export_plot_ps",
        title: "Schematic: Export Postscript",
        source: "SCH",
        default_description: "Export Postscript",
    },
    JobTypeInfo {
        kind: "sch_erc",
        title: "Schematic: Perform ERC",
        source: "SCH",
        default_description: "Perform ERC",
    },
    JobTypeInfo {
        kind: "special_execute",
        title: "Special: Execute Command",
        source: "",
        default_description: "Execute Command",
    },
    JobTypeInfo {
        kind: "special_copyfiles",
        title: "Special: Copy Files",
        source: "",
        default_description: "Copy Files",
    },
];

pub(crate) fn job_type_info(kind: &str) -> Option<&'static JobTypeInfo> {
    JOB_TYPES.iter().find(|info| info.kind == kind)
}

pub(crate) fn source_for_kind(kind: &str) -> &'static str {
    job_type_info(kind).map(|info| info.source).unwrap_or("")
}

pub(crate) fn title_for_kind(kind: &str) -> String {
    job_type_info(kind).map(|info| info.title.to_string()).unwrap_or_else(|| kind.to_string())
}

pub(crate) fn default_description_for_kind(kind: &str) -> String {
    job_type_info(kind)
        .map(|info| info.default_description.to_string())
        .unwrap_or_else(|| kind.to_string())
}

/// Default settings for a newly added job type.
pub(crate) fn default_job_settings(kind: &str) -> Value {
    match kind {
        "pcb_drc" => json!({
            "description": "",
            "fail_on_error": true,
            "format": "report",
            "output_filename": "drc.rpt",
            "parity": false,
            "report_all_track_errors": false,
            "severity": 32,
            "units": "mm"
        }),
        "pcb_export_pos" => json!({
            "description": "",
            "exclude_dnp": true,
            "format": "csv",
            "output_filename": "positions.csv",
            "side": "both",
            "single_file": true,
            "smd_only": false,
            "units": "mm"
        }),
        "sch_export_bom" => json!({
            "bom_format_preset_name": "",
            "bom_preset_name": "",
            "description": "",
            "exclude_dnp": false,
            "field_delimiter": ",",
            "include_excluded_from_bom": false,
            "output_filename": "bom.csv",
            "ref_delimiter": ",",
            "sort_asc": true,
            "sort_field": "Reference",
            "string_delimiter": "\""
        }),
        "sch_export_netlist" => json!({
            "description": "",
            "format": "kicadsexpr",
            "output_filename": "netlist.net"
        }),
        "special_execute" => json!({ "command": "", "description": "" }),
        "special_copyfiles" => json!({ "description": "", "files": [] }),
        _ => json!({ "description": "" }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JobsetOutputKind {
    Folder,
    Archive,
}

impl JobsetOutputKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Archive => "archive",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::Archive => "Archive",
        }
    }

    fn parse(value: &str) -> io::Result<Self> {
        match value {
            "folder" => Ok(Self::Folder),
            "archive" => Ok(Self::Archive),
            other => Err(invalid(format!("unsupported jobset output type '{other}'"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JobsetJob {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) description: String,
    pub(crate) settings: Value,
}

impl JobsetJob {
    pub(crate) fn source(&self) -> &'static str {
        source_for_kind(&self.kind)
    }

    pub(crate) fn effective_description(&self) -> String {
        if self.description.trim().is_empty() {
            default_description_for_kind(&self.kind)
        } else {
            self.description.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JobsetOutput {
    pub(crate) id: String,
    pub(crate) kind: JobsetOutputKind,
    pub(crate) description: String,
    pub(crate) only: Vec<String>,
    pub(crate) settings: Value,
}

impl JobsetOutput {
    pub(crate) fn effective_description(&self) -> String {
        if self.description.trim().is_empty() {
            self.kind.label().to_string()
        } else {
            self.description.clone()
        }
    }

    pub(crate) fn output_path(&self) -> &str {
        self.settings.get("output_path").and_then(Value::as_str).unwrap_or("")
    }

    pub(crate) fn includes_job(&self, job_id: &str) -> bool {
        self.only.is_empty() || self.only.iter().any(|id| id == job_id)
    }
}

/// One editable `.kicad_jobset` document.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Jobset {
    path: PathBuf,
    jobs: Vec<JobsetJob>,
    outputs: Vec<JobsetOutput>,
    extra: Map<String, Value>,
    dirty: bool,
}

impl Jobset {
    /// Create and save a new jobset with KiCad's default folder destination.
    pub(crate) fn create(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let mut jobset = Self {
            path: path.to_path_buf(),
            jobs: Vec::new(),
            outputs: Vec::new(),
            extra: Map::new(),
            dirty: true,
        };
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|stem| !stem.is_empty())
            .unwrap_or_else(|| "jobs".to_string());
        jobset.add_output(JobsetOutputKind::Folder, &name, &name);
        jobset.save()?;
        Ok(jobset)
    }

    /// Load an existing `.kicad_jobset` file.
    pub(crate) fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let text = fs::read_to_string(path)?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| invalid(format!("invalid jobset JSON: {error}")))?;
        let object = value.as_object().ok_or_else(|| invalid("jobset JSON must be an object"))?;
        let jobs = match object.get("jobs") {
            Some(Value::Array(items)) => {
                items.iter().map(parse_job).collect::<io::Result<Vec<_>>>()?
            }
            Some(_) => return Err(invalid("jobset 'jobs' must be an array")),
            None => Vec::new(),
        };
        let outputs = match object.get("outputs") {
            Some(Value::Array(items)) => {
                items.iter().map(parse_output).collect::<io::Result<Vec<_>>>()?
            }
            Some(_) => return Err(invalid("jobset 'outputs' must be an array")),
            None => Vec::new(),
        };
        let mut extra = Map::new();
        for (key, value) in object {
            if !matches!(key.as_str(), "jobs" | "outputs" | "meta") {
                extra.insert(key.clone(), value.clone());
            }
        }
        Ok(Self { path: path.to_path_buf(), jobs, outputs, extra, dirty: false })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    pub(crate) fn jobs(&self) -> &[JobsetJob] {
        &self.jobs
    }

    pub(crate) fn outputs(&self) -> &[JobsetOutput] {
        &self.outputs
    }

    pub(crate) fn dirty(&self) -> bool {
        self.dirty
    }

    pub(crate) fn to_value(&self) -> Value {
        let mut object = Map::new();
        object
            .insert("jobs".to_string(), Value::Array(self.jobs.iter().map(job_to_value).collect()));
        object.insert("meta".to_string(), json!({ "version": 1 }));
        object.insert(
            "outputs".to_string(),
            Value::Array(self.outputs.iter().map(output_to_value).collect()),
        );
        for (key, value) in &self.extra {
            object.insert(key.clone(), value.clone());
        }
        Value::Object(object)
    }

    /// Save through a temporary sibling so an interrupted write keeps the old file.
    pub(crate) fn save(&mut self) -> io::Result<()> {
        if let Some(parent) = self.path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let mut text = serde_json::to_string_pretty(&self.to_value())
            .map_err(|error| invalid(format!("could not serialize jobset: {error}")))?;
        text.push('\n');
        let temporary = self.path.with_extension("kicad_jobset.tmp");
        fs::write(&temporary, text)?;
        fs::rename(&temporary, &self.path)?;
        self.dirty = false;
        Ok(())
    }

    pub(crate) fn add_job(&mut self, kind: &str) -> usize {
        let job = JobsetJob {
            id: Uuid::new_v4().to_string(),
            kind: kind.to_string(),
            description: String::new(),
            settings: default_job_settings(kind),
        };
        self.jobs.push(job);
        self.dirty = true;
        self.jobs.len() - 1
    }

    pub(crate) fn remove_job(&mut self, index: usize) {
        if index < self.jobs.len() {
            self.jobs.remove(index);
            self.dirty = true;
        }
    }

    pub(crate) fn move_job_up(&mut self, index: usize) {
        if index > 0 && index < self.jobs.len() {
            self.jobs.swap(index, index - 1);
            self.dirty = true;
        }
    }

    pub(crate) fn move_job_down(&mut self, index: usize) {
        if index + 1 < self.jobs.len() {
            self.jobs.swap(index, index + 1);
            self.dirty = true;
        }
    }

    pub(crate) fn set_job_description(&mut self, index: usize, description: &str) {
        if let Some(job) = self.jobs.get_mut(index) {
            let trimmed = description.trim();
            let value = if trimmed == default_description_for_kind(&job.kind) || trimmed.is_empty()
            {
                String::new()
            } else {
                trimmed.to_string()
            };
            if job.description != value {
                job.description = value;
                self.dirty = true;
            }
        }
    }

    pub(crate) fn add_output(
        &mut self,
        kind: JobsetOutputKind,
        description: &str,
        output_path: &str,
    ) -> usize {
        let output = JobsetOutput {
            id: Uuid::new_v4().to_string(),
            kind,
            description: description.to_string(),
            only: Vec::new(),
            settings: json!({ "output_path": output_path }),
        };
        self.outputs.push(output);
        self.dirty = true;
        self.outputs.len() - 1
    }

    pub(crate) fn remove_output(&mut self, index: usize) {
        if index < self.outputs.len() {
            self.outputs.remove(index);
            self.dirty = true;
        }
    }

    pub(crate) fn set_output_description(&mut self, index: usize, description: &str) {
        if let Some(output) = self.outputs.get_mut(index) {
            let trimmed = description.trim();
            let value = if trimmed.is_empty() || trimmed == output.kind.label() {
                String::new()
            } else {
                trimmed.to_string()
            };
            if output.description != value {
                output.description = value;
                self.dirty = true;
            }
        }
    }

    pub(crate) fn set_output_path(&mut self, index: usize, output_path: &str) {
        if let Some(output) = self.outputs.get_mut(index) {
            let value = output_path.trim();
            if output.output_path() != value {
                if !output.settings.is_object() {
                    output.settings = json!({});
                }
                if let Some(object) = output.settings.as_object_mut() {
                    object.insert("output_path".to_string(), Value::String(value.to_string()));
                }
                self.dirty = true;
            }
        }
    }

    pub(crate) fn jobs_for_output(&self, output_index: usize) -> Vec<&JobsetJob> {
        let Some(output) = self.outputs.get(output_index) else {
            return Vec::new();
        };
        self.jobs.iter().filter(|job| output.includes_job(&job.id)).collect()
    }
}

fn parse_job(value: &Value) -> io::Result<JobsetJob> {
    let object = value.as_object().ok_or_else(|| invalid("jobset job entry must be an object"))?;
    let kind = required_string(object, "type", "job")?;
    let id = required_string(object, "id", "job")?;
    let description = object.get("description").and_then(Value::as_str).unwrap_or("").to_string();
    let settings = match object.get("settings") {
        Some(settings) if settings.is_object() => settings.clone(),
        Some(_) => return Err(invalid(format!("job '{kind}' settings must be an object"))),
        None => json!({}),
    };
    Ok(JobsetJob { id, kind, description, settings })
}

fn parse_output(value: &Value) -> io::Result<JobsetOutput> {
    let object =
        value.as_object().ok_or_else(|| invalid("jobset output entry must be an object"))?;
    let kind = JobsetOutputKind::parse(&required_string(object, "type", "output")?)?;
    let id = match object.get("id").and_then(Value::as_str) {
        Some(id) if !id.is_empty() => id.to_string(),
        _ => Uuid::new_v4().to_string(),
    };
    let description = object.get("description").and_then(Value::as_str).unwrap_or("").to_string();
    let only = match object.get("only") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| invalid("jobset output 'only' entries must be strings"))
            })
            .collect::<io::Result<Vec<_>>>()?,
        Some(_) => return Err(invalid("jobset output 'only' must be an array")),
        None => Vec::new(),
    };
    let settings = match object.get("settings") {
        Some(settings) if settings.is_object() => settings.clone(),
        Some(_) => return Err(invalid("jobset output settings must be an object")),
        None => json!({}),
    };
    Ok(JobsetOutput { id, kind, description, only, settings })
}

fn required_string(object: &Map<String, Value>, key: &str, context: &str) -> io::Result<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| invalid(format!("jobset {context} is missing string field '{key}'")))
}

fn job_to_value(job: &JobsetJob) -> Value {
    json!({
        "id": job.id,
        "type": job.kind,
        "description": job.description,
        "settings": job.settings
    })
}

fn output_to_value(output: &JobsetOutput) -> Value {
    json!({
        "id": output.id,
        "type": output.kind.as_str(),
        "only": output.only,
        "description": output.description,
        "settings": output.settings
    })
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let directory = std::env::temp_dir().join(format!("kaicad-jobset-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).expect("create temp directory");
        directory
    }

    #[test]
    fn loads_kicad_jobset_and_preserves_unknown_job_types() {
        let root = temp_dir();
        let path = root.join("future.kicad_jobset");
        fs::write(
            &path,
            r#"{
  "jobs": [
    {
      "description": "",
      "id": "5261b358-63a1-4bc8-a8b2-6ec2ba79eafc",
      "settings": { "some_future_option": true },
      "type": "special_from_the_future"
    }
  ],
  "meta": { "version": 1 },
  "outputs": [
    {
      "description": "Out folder",
      "id": "d9bbe1ae-e64d-4b3c-9bcd-e5b57a5a3b31",
      "settings": { "output_path": "out/" },
      "type": "folder"
    }
  ]
}"#,
        )
        .expect("write jobset fixture");
        let mut jobset = Jobset::load(&path).expect("load jobset");
        assert_eq!(jobset.jobs().len(), 1);
        assert_eq!(jobset.jobs()[0].kind, "special_from_the_future");
        assert_eq!(jobset.jobs()[0].settings["some_future_option"], json!(true));
        assert_eq!(jobset.outputs().len(), 1);
        assert_eq!(jobset.outputs()[0].kind, JobsetOutputKind::Folder);
        assert_eq!(jobset.outputs()[0].output_path(), "out/");
        assert!(!jobset.dirty());

        let saved = root.join("saved.kicad_jobset");
        jobset.path = saved.clone();
        jobset.save().expect("save jobset");
        let reloaded = Jobset::load(&saved).expect("reload jobset");
        assert_eq!(reloaded.jobs(), jobset.jobs());
        assert_eq!(reloaded.outputs(), jobset.outputs());
        let raw: Value =
            serde_json::from_str(&fs::read_to_string(&saved).expect("read saved")).expect("json");
        assert_eq!(raw["meta"]["version"], json!(1));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn new_jobset_has_a_folder_output_and_edits_persist() {
        let root = temp_dir();
        let path = root.join("release.kicad_jobset");
        let mut jobset = Jobset::create(&path).expect("create jobset");
        assert_eq!(jobset.outputs().len(), 1);
        assert_eq!(jobset.outputs()[0].kind, JobsetOutputKind::Folder);
        assert_eq!(jobset.outputs()[0].output_path(), "release");
        assert!(!jobset.dirty());

        let drc = jobset.add_job("pcb_drc");
        let gerbers = jobset.add_job("pcb_export_gerbers");
        assert_eq!(jobset.jobs()[drc].source(), "PCB");
        assert_eq!(jobset.jobs_for_output(0).len(), 2);
        jobset.move_job_up(gerbers);
        assert_eq!(jobset.jobs()[drc].kind, "pcb_export_gerbers");
        assert_eq!(jobset.jobs()[gerbers].kind, "pcb_drc");
        jobset.set_job_description(gerbers, "check clearances");
        assert_eq!(jobset.jobs()[gerbers].effective_description(), "check clearances");
        jobset.set_output_path(0, "output/");
        jobset.add_output(
            JobsetOutputKind::Archive,
            "Gerber archive",
            "output/${PROJECTNAME}-gerber.zip",
        );
        assert_eq!(jobset.outputs().len(), 2);
        jobset.remove_output(1);
        assert_eq!(jobset.outputs().len(), 1);
        assert!(jobset.dirty());
        jobset.save().expect("save edited jobset");

        let reloaded = Jobset::load(&path).expect("reload");
        assert_eq!(reloaded.jobs().len(), 2);
        assert_eq!(reloaded.jobs()[0].kind, "pcb_export_gerbers");
        assert_eq!(reloaded.jobs()[1].effective_description(), "check clearances");
        assert_eq!(reloaded.outputs()[0].output_path(), "output/");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn output_only_filter_and_removed_jobs_are_handled() {
        let root = temp_dir();
        let path = root.join("filter.kicad_jobset");
        let mut jobset = Jobset::create(&path).expect("create");
        let first = jobset.add_job("sch_export_bom");
        let second = jobset.add_job("sch_export_netlist");
        let first_id = jobset.jobs()[first].id.clone();
        let second_id = jobset.jobs()[second].id.clone();
        jobset.outputs[0].only = vec![second_id.clone()];
        assert_eq!(jobset.jobs_for_output(0).len(), 1);
        assert_eq!(jobset.jobs_for_output(0)[0].id, second_id);
        jobset.remove_job(second);
        assert_eq!(jobset.jobs_for_output(0).len(), 0);
        assert_eq!(jobset.jobs()[0].id, first_id);
        assert_eq!(jobset.outputs[0].only, vec![second_id]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn malformed_jobsets_are_rejected() {
        let root = temp_dir();
        let path = root.join("bad.kicad_jobset");
        for text in [
            "{ not json",
            "[]",
            r#"{"jobs":{},"outputs":[]}"#,
            r#"{"jobs":[{"type":"pcb_drc"}],"outputs":[]}"#,
            r#"{"jobs":[],"outputs":[{"type":"bogus"}]}"#,
        ] {
            fs::write(&path, text).expect("write bad jobset");
            let error = Jobset::load(&path).expect_err("invalid jobset must fail");
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{text}");
        }
        let _ = fs::remove_dir_all(root);
    }
}
