mod images;
mod protocol;
use crate::{
    Args, Budget, Profile, Result,
    assembly::{Assembly, read_file, regular},
    check_cancel, hash,
    publish::Stage,
    supervisor,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use idmlflow_core::*;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

pub struct Helper {
    node: OsString,
    script: PathBuf,
    config: Value,
    budget: Budget,
    timeout: Duration,
    reference: Value,
    reference_receipt: Value,
    image_wasm_path: Option<PathBuf>,
}
impl Helper {
    pub fn new(args: &Args, profile: &Profile) -> Result<Self> {
        let budget = profile
            .pandoc
            .clone()
            .ok_or("convert requires pandoc limits including maxRssBytes")?;
        let timeout = profile.timeout_ms.ok_or("convert requires timeoutMs")?;
        let root=env::var_os("IDMLFLOW_PACKAGE_ROOT").map(PathBuf::from).filter(|p|p.is_absolute()).ok_or("Run pnpm cli or select an absolute installed IDMLFLOW_PACKAGE_ROOT for the packaged helper")?;
        let script = root.join("dist/node/pandoc-helper.js");
        if !script.is_file() {
            return Err(format!(
                "Missing compiled helper {}. Run pnpm build:node.",
                script.display()
            )
            .into());
        }
        let node = env::var_os("IDMLFLOW_NODE")
            .map(PathBuf::from)
            .or_else(|| {
                env::split_paths(&env::var_os("PATH")?)
                    .map(|p| p.join("node"))
                    .find(|p| p.is_absolute() && p.is_file())
            })
            .filter(|p| p.is_absolute() && p.is_file())
            .ok_or("Native conversion requires Node >=22")?;
        let asset = PathBuf::from(args.required("pandoc-wasm")?).canonicalize()?;
        let pin: Value =
            serde_json::from_str(include_str!("../../../../src/pandoc/asset-manifest.json"))?;
        let mut f = regular(&asset)?;
        let expected = pin["wasm"]["bytes"]
            .as_u64()
            .ok_or("Missing Pandoc asset size")?;
        if f.metadata()?.len() != expected {
            return Err("Pandoc WASM size mismatch".into());
        }
        let mut digest = Sha256::new();
        let count = std::io::copy(&mut (&mut f).take(expected + 1), &mut digest)?;
        if count != expected || pin["wasm"]["sha256"] != format!("{:x}", digest.finalize()) {
            return Err("Pandoc WASM integrity mismatch".into());
        }
        let (reference, reference_receipt) = if let Some(path) = args.optional("reference-doc") {
            let bytes = read_file(Path::new(path), budget.max_input_bytes.get())?;
            let digest = hash(&bytes);
            let format = args.required("format")?;
            (
                json!({"filename":path,"bytes":STANDARD.encode(bytes)}),
                json!({"originalPath":path,"filename":format!("ref-{digest}.{format}"),"sha256":digest}),
            )
        } else {
            (Value::Null, Value::Null)
        };
        Ok(Self {
            node: node.into(),
            script,
            config: json!({"pandocWasmPath":asset,"budget":budget,"timeoutMs":timeout}),
            timeout: Duration::from_millis(timeout.get()),
            budget,
            reference,
            reference_receipt,
            image_wasm_path: args
                .optional("image-wasm")
                .map(std::path::absolute)
                .transpose()?,
        })
    }
    fn call<T: serde::Serialize, R: serde::de::DeserializeOwned>(
        &self,
        kind: protocol::Kind,
        data: &T,
        limit: u64,
    ) -> Result<R> {
        let max_in = usize::try_from(65536 + 4 * limit + 2 * self.budget.max_input_bytes.get())?;
        let output_budget = match kind {
            protocol::Kind::Image => 2 * self.budget.max_input_bytes.get(),
            protocol::Kind::Math => 2 * self.budget.max_output_bytes.get() + limit,
            protocol::Kind::Write => 2 * self.budget.max_output_bytes.get(),
        };
        let max_out = usize::try_from(65536 + output_budget)?;
        let input = protocol::encode(kind, &self.config, data, max_in)?;
        let (out, success) = supervisor::exchange(
            &self.node,
            &self.script,
            &input,
            max_in,
            max_out,
            self.timeout,
        )?;
        protocol::parse(&out, success)
    }
}
pub struct Conversion {
    helper: Helper,
    profile: EditorialProfile,
    mapping: MappingProfile,
    target: ProjectionTarget,
    format: String,
}
pub struct Compatibility {
    options: CompatibilityOptions,
    command: CompatCommand,
}
#[derive(serde::Serialize)]
#[serde(untagged)]
enum CompatCommand {
    Inspect,
    Hub,
    Docbook(DocBookOptions),
    Styles(StyleExportRequest),
    Modify(ModifyRequest),
}
pub enum Invocation {
    Convert(Box<Conversion>),
    Compatibility(Compatibility),
}
impl Invocation {
    pub fn load(args: &Args, profile: &Profile) -> Result<Self> {
        let limit = profile.engine.max_artifact_bytes.get();
        if args.verb == "convert" {
            let format = args.required("format")?;
            let fmt: ProjectionFormat = serde_json::from_value(json!(format))?;
            if fmt == ProjectionFormat::Ast {
                return Err("A writer format is required".into());
            }
            let mut target = args.json_or(
                "target",
                limit,
                ProjectionTarget {
                    format: fmt,
                    ..Default::default()
                },
            )?;
            if args.optional("image-wasm").is_some() {
                target
                    .image_conversion
                    .get_or_insert(ImageConversionPolicy::TiffToPngV1);
            }
            if target.format != fmt {
                return Err("Target format must match --format".into());
            }
            Ok(Self::Convert(Box::new(Conversion {
                profile: args.json_or("editorial", limit, Default::default())?,
                mapping: args.json("mapping", limit)?,
                target,
                format: format.into(),
                helper: Helper::new(args, profile)?,
            })))
        } else {
            let options = args.json_or("options", limit, Default::default())?;
            let command = match args.verb.as_str() {
                "inspect" => CompatCommand::Inspect,
                "hub" => CompatCommand::Hub,
                "docbook" => {
                    CompatCommand::Docbook(args.json_or("request", limit, Default::default())?)
                }
                "modify" => {
                    CompatCommand::Modify(args.json_or("request", limit, Default::default())?)
                }
                "styles" => {
                    use StyleExportKind::*;
                    CompatCommand::Styles(args.json_or(
                        "request",
                        limit,
                        StyleExportRequest {
                            profile_version: 1,
                            outputs: vec![Css, Ods, TemplateJson, CoverageReport],
                            override_policy: Default::default(),
                            mapping: vec![],
                        },
                    )?)
                }
                _ => return Err("Unknown compatibility command".into()),
            };
            Ok(Self::Compatibility(Compatibility { options, command }))
        }
    }
}
pub struct Book<'a> {
    engine: Engine,
    id: DocumentId,
    assembly: &'a Assembly,
    limits: &'a Limits,
    diagnostics: Vec<Diagnostic>,
    pub source_hash: String,
}
impl<'a> Book<'a> {
    pub fn open(assembly: &'a Assembly, path: &str, limits: &'a Limits) -> Result<Self> {
        let bytes = assembly.read(path, limits.max_package_bytes.get())?;
        let mut engine = Engine::new();
        let id = engine
            .open_with_resources(
                &bytes,
                OpenResources::Assembly(AssemblyManifest {
                    document_path: path.into(),
                    entries: assembly.manifest.clone(),
                }),
                limits.clone(),
            )?
            .value;
        let source_hash = engine.package_metadata(id)?.value.source_hash.clone();
        Ok(Self {
            engine,
            id,
            assembly,
            limits,
            source_hash,
            diagnostics: vec![],
        })
    }
    fn record<T>(&mut self, output: OperationOutput<T>) -> T {
        self.diagnostics.extend(output.diagnostics);
        output.value
    }
    fn operation<T>(
        &mut self,
        stage: StageRef,
        spec: OperationSpec,
        mut invoke: impl FnMut(&mut Engine) -> EngineResult<T>,
    ) -> Result<OperationOutput<T>> {
        let mut supplied = BTreeSet::new();
        let result = (|| {
            let mut needs = self.engine.resource_requirements(stage, spec)?.value;
            loop {
                check_cancel()?;
                if !needs.is_empty() {
                    let before = supplied.len();
                    if needs.len() as u64 > self.limits.max_entries.get() {
                        return Err("Resource request count limit".into());
                    }
                    for need in needs.drain(..) {
                        if !supplied.insert(need.resource_id.clone()) {
                            continue;
                        }
                        let bytes = self.assembly.resource(
                            &need.resource_id,
                            need.max_bytes
                                .get()
                                .min(self.limits.max_part_bytes.get())
                                .min(self.limits.max_media_cache_bytes.get()),
                        )?;
                        self.engine.supply_resource(
                            self.id,
                            SuppliedResource {
                                generation: self.id.resource_generation(),
                                resource_id: need.resource_id,
                                byte_length: (bytes.len() as u64).try_into()?,
                                bytes,
                            },
                        )?;
                    }
                    if supplied.len() == before {
                        return Err("Resource request made no progress".into());
                    }
                }
                match invoke(&mut self.engine) {
                    Ok(v) => return Ok(v),
                    Err(EngineError::ResourceRequired(late)) => needs = late,
                    Err(e) => return Err(e.into()),
                }
            }
        })();
        self.engine
            .evict_resources(self.id, supplied.into_iter().collect())?;
        result
    }
    pub fn convert(&mut self, command: &Conversion, stage: &mut Stage) -> Result<Value> {
        let Conversion {
            helper,
            profile,
            mapping,
            target,
            format,
        } = command;
        let format = format.as_str();
        let limit = self.limits.max_artifact_bytes.get();
        let id = self.id;
        let editorial = self.operation(
            StageRef::Document(id),
            OperationSpec::BuildEditorial {
                profile: profile.clone(),
            },
            |e| e.build_editorial(id, profile.clone()),
        )?;
        let editorial = self.record(editorial);
        let mapped = self.operation(
            StageRef::Editorial(editorial),
            OperationSpec::ApplyMapping {
                profile: mapping.clone(),
            },
            |e| e.apply_mapping(editorial, mapping.clone()),
        )?;
        let mapped = self.record(mapped);
        let pre = self.operation(
            StageRef::Mapped(mapped),
            OperationSpec::PreparePandoc {
                target: target.clone(),
            },
            |e| e.prepare_pandoc(mapped, target.clone()),
        )?;
        let mut preparation = self.record(pre);
        // The engine owns its prepared descriptors. Drop the returned buffers before calling helpers.
        drop(std::mem::take(&mut preparation.resources));
        let mut remaining = helper.budget.max_input_bytes.get();
        let derivatives = self.image_derivatives(helper, &mut preparation, &mut remaining)?;
        let ProjectionPreparation {
            id: pid,
            generation,
            model_hash,
            profile_hash,
            math_requests,
            ..
        } = preparation;
        // Only formulas and their native generation/occurrence identities enter the math exchange.
        let supplements: Vec<MathSupplement> = if math_requests.is_empty() {
            vec![]
        } else {
            let data = protocol::MathData {
                id: pid,
                generation,
                model_hash: &model_hash,
                profile_hash: &profile_hash,
                math_requests: &math_requests,
            };
            helper
                .call::<_, protocol::MathReply>(protocol::Kind::Math, &data, limit)?
                .supplements
        };
        let output = self.operation(
            StageRef::Preparation(pid),
            OperationSpec::ToPandoc {
                supplements: supplements.clone(),
            },
            |e| e.to_pandoc(pid, supplements.clone()),
        )?;
        self.engine.release_stage(StageRef::Preparation(pid))?;
        let versions = output.versions;
        self.diagnostics.extend(output.diagnostics);
        let mut projection = output.value;
        let mut resources = BTreeMap::new();
        for resource in &projection.resources {
            if resource
                .bytes
                .as_ref()
                .is_some_and(|bytes| bytes.len() as u64 > helper.budget.max_input_bytes.get())
            {
                return Err("Native embedded media exceeds writer input budget".into());
            }
            let Some(MediaOrigin::Manifest(id)) = &resource.origin else {
                continue;
            };
            if resource.derivation.is_some()
                || resource.placeholder.is_some()
                || resources.contains_key(&id.0)
            {
                continue;
            }
            if (resources.len() + derivatives.len()) as u64 >= helper.budget.max_files.get() {
                return Err("Writer resource count limit".into());
            }
            let bytes = self.assembly.resource(
                id,
                remaining
                    .min(self.limits.max_part_bytes.get())
                    .min(self.limits.max_media_cache_bytes.get()),
            )?;
            remaining -= bytes.len() as u64;
            resources.insert(id.0.clone(), STANDARD.encode(bytes));
        }
        let data = protocol::WriteData {
            projection: &projection,
            generation,
            versions: &versions,
            diagnostics: &self.diagnostics,
            resources: &resources,
            derivatives: &derivatives,
            reference: &helper.reference,
        };
        let result: protocol::WriteReply = helper.call(protocol::Kind::Write, &data, limit)?;
        let receipt = &result.receipt;
        // The writer has consumed these exact octets. Receipt comparison only
        // needs the native descriptors and must never expand the buffers.
        for resource in &mut projection.resources {
            drop(resource.bytes.take())
        }
        protocol::check_receipt(
            &projection,
            &versions,
            receipt,
            &helper.config["budget"],
            &helper.reference_receipt,
            format,
        )?;
        if result.diagnostics != serde_json::to_value(&self.diagnostics)? {
            return Err("Writer diagnostics differ from native projection".into());
        }
        let document = decode(&result.document, helper.budget.max_output_bytes.get())?;
        if receipt["sourceHash"] != self.source_hash
            || receipt["modelHash"] != model_hash
            || receipt["profileHash"] != profile_hash
            || receipt["target"]["format"] != format
            || receipt["runtime"]["pandoc"] != "3.9"
            || receipt["artifact"]["sha256"] != hash(&document)
            || receipt["artifact"]["byteLength"] != document.len()
        {
            return Err("Invalid native writer receipt".into());
        }
        let ext = if format == "markdown" { "md" } else { format };
        stage.write(&format!("document.{ext}"), &document)?;
        let files = &result.files;
        let mut expected = BTreeMap::new();
        for media in receipt["media"].as_array().ok_or("Missing media receipt")? {
            if media["disposition"] == "linked" {
                let name = media["filename"]
                    .as_str()
                    .ok_or("Missing linked filename")?;
                if format != "markdown" || !name.starts_with("r-") || name.contains(['/', '\\']) {
                    return Err("Invalid linked file".into());
                }
                if let Some(previous) = expected.insert(name, &media["sha256"])
                    && previous != &media["sha256"]
                {
                    return Err("Conflicting linked file digest".into());
                }
            }
        }
        if files.len() != expected.len() {
            return Err("Linked file count mismatch".into());
        }
        for (name, expected_hash) in expected {
            let bytes = decode(
                files.get(name).ok_or("Missing linked file")?,
                helper.budget.max_output_bytes.get(),
            )?;
            if expected_hash != &hash(&bytes) {
                return Err("Invalid linked file digest".into());
            }
            stage.write(name, &bytes)?;
        }
        stage.write("receipt.json", &serde_json::to_vec(receipt)?)?;
        Ok(json!({"format":format,"editorial":profile,"mapping":mapping,"target":target}))
    }
    pub fn compatibility(
        &mut self,
        settings: &Compatibility,
        verb: &str,
        stage: &mut Stage,
    ) -> Result<Value> {
        let id = self.id;
        let Compatibility {
            options: opts,
            command,
        } = settings;
        let mut effective_request = serde_json::to_value(command)?;
        let mut reports = vec![];
        if matches!(command, CompatCommand::Inspect) {
            let result = self.engine.inspect(
                id,
                InspectOptions {
                    compatibility: opts.clone(),
                },
            )?;
            stage.write("inspection.json", &serde_json::to_vec(&result)?)?;
            self.record(result);
        } else {
            let c = self.engine.build_compound(id, opts.clone())?;
            let c = self.record(c);
            let sets = if let CompatCommand::Modify(request) = command {
                vec![self.operation(
                    StageRef::Compound(c),
                    OperationSpec::Modify {
                        request: request.clone(),
                    },
                    |e| e.modify(c, request.clone()),
                )?]
            } else {
                let s = self.engine.build_sorted(c, opts.clone())?;
                let s = self.record(s);
                let t = self.engine.to_tagged(s, opts.clone())?;
                let t = self.record(t);
                let h = self.operation(
                    StageRef::Tagged(t),
                    OperationSpec::ToHub {
                        options: opts.clone(),
                    },
                    |e| e.to_hub(t, opts.clone()),
                )?;
                let h = self.record(h);
                match command {
                    CompatCommand::Hub => {
                        let mut v = vec![];
                        for (st, outputs) in [
                            (StageRef::Compound(c), vec![ArtifactKind::Statistics]),
                            (
                                StageRef::Hub(h),
                                vec![ArtifactKind::HubXml, ArtifactKind::Media],
                            ),
                        ] {
                            let req = ArtifactRequest {
                                outputs,
                                source_context: Default::default(),
                                statistics_instant: None,
                            };
                            v.push(self.operation(
                                st,
                                OperationSpec::Artifacts {
                                    request: req.clone(),
                                },
                                |e| e.artifacts(st, req.clone()),
                            )?);
                        }
                        v
                    }
                    CompatCommand::Docbook(options) => {
                        vec![self.operation(
                            StageRef::Hub(h),
                            OperationSpec::ToDocBook {
                                options: options.clone(),
                            },
                            |e| e.to_docbook(h, options.clone()),
                        )?]
                    }
                    CompatCommand::Styles(request) => {
                        vec![self.operation(
                            StageRef::Hub(h),
                            OperationSpec::Styles {
                                request: request.clone(),
                            },
                            |e| e.styles(h, request.clone()),
                        )?]
                    }
                    _ => unreachable!(),
                }
            };
            for set in sets {
                let set = self.record(set);
                if matches!(command, CompatCommand::Modify(_)) {
                    effective_request["export"]["disableImages"] = set
                        .effective_options
                        .values
                        .get("disable-images")
                        .ok_or("Missing effective modify image option")?
                        .clone();
                }
                let mut entries = vec![];
                for a in set.artifacts {
                    stage.write(&a.name, &a.bytes)?;
                    entries.push(json!({"name":a.name,"source":a.source,"kind":a.kind,"mediaType":a.media_type}));
                }
                reports.push(json!({"effectiveOptions":set.effective_options,"mediaReferences":set.media_references,"artifacts":entries,"diagnostics":set.diagnostics}));
            }
        }
        Ok(
            json!({"command":verb,"compatibility":opts,"artifacts":reports,"request":effective_request}),
        )
    }
    pub fn finish(self, stage: &mut Stage, path: &str, settings: &Value) -> Result<()> {
        let mut engine = self.engine;
        engine.release(self.id)?;
        stage.manifest(
            path,
            &self.source_hash,
            &serde_json::to_value(self.diagnostics)?,
            settings,
        )
    }
}
fn decode(s: &str, max: u64) -> Result<Vec<u8>> {
    if s.len() as u64 > 4 * max.div_ceil(3) {
        return Err("Output byte limit".into());
    }
    let b = STANDARD.decode(s)?;
    if b.len() as u64 > max {
        return Err("Output byte limit".into());
    }
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn compatibility_artifacts_and_attestation_use_the_captured_request() {
        let _guard = crate::SIGNAL_TEST.lock().unwrap();
        let dir =
            std::env::temp_dir().join(format!("idmlflow-typed-request-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("request.json");
        fs::write(
            &path,
            r#"{"export":{"outputDirectory":"captured/","disableImages":true}}"#,
        )
        .unwrap();
        let args = Args {
            verb: "modify".into(),
            values: [("request".into(), path.to_str().unwrap().into())].into(),
        };
        let engine=serde_json::from_value(json!({"maxPackageBytes":1000000,"maxEntries":1000,"maxPartBytes":1000000,"maxExpandedBytes":10000000,"maxXmlDepth":100,"maxXmlNodes":100000,"maxXmlTextBytes":1000000,"maxMediaCacheBytes":1000000,"maxArtifactBytes":10000000})).unwrap();
        let profile = Profile {
            schema_version: 1,
            engine,
            pandoc: None,
            timeout_ms: None,
        };
        let Invocation::Compatibility(config) = Invocation::load(&args, &profile).unwrap() else {
            unreachable!()
        };
        fs::write(
            &path,
            r#"{"export":{"outputDirectory":"changed/","disableImages":false}}"#,
        )
        .unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/fixtures/synthetic/math/equation-only.idml");
        let assembly = Assembly::open(&source, &profile.engine).unwrap();
        let mut book = Book::open(&assembly, &assembly.documents[0], &profile.engine).unwrap();
        let output =
            crate::publish::OutputDir::open(&dir, profile.engine.max_entries.get()).unwrap();
        let mut stage = Stage::new(&output, profile.engine.max_artifact_bytes.get()).unwrap();
        let settings = book.compatibility(&config, "modify", &mut stage).unwrap();
        let effective = &settings["artifacts"][0]["effectiveOptions"]["values"];
        assert_eq!(
            settings["request"]["export"]["outputDirectory"],
            "captured/"
        );
        assert_eq!(effective["output-directory"], "captured/");
        assert_eq!(effective["disable-images"], true);
        drop(stage);
        fs::remove_dir_all(dir).unwrap();
    }
}
