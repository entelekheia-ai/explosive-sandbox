// SPDX-License-Identifier: Apache-2.0
//! One run as it is asked for, from its spec to every answer about it. The command line's `run` and the tools of a model come through
//! here, so both get the same answers.

use std::path::{Path, PathBuf};

use explosive_sandbox_core::certificate::Request;

use crate::certificate::{self, Compared, Consent, Declared};
use crate::context::RunContext;
use crate::data;
use crate::journal;
use crate::policy::Refusal;
use crate::process;
use crate::spec::RunSpec;
use crate::stage::trash;
use crate::state::Entry;
use crate::verdict::Verdict;
use crate::verify::{self, Asker, Offline};

/// What is asked beside the spec.
pub struct Asked<'a> {
    pub entry: Entry,
    /// Keep no text of the run.
    pub secure: bool,
    /// Compare the run once it has ended.
    pub verify: bool,
    /// What to write in a declaration of the run, when one is asked for.
    pub certificate: Option<Request>,
    /// Ask no registry.
    pub offline: bool,
    /// On whose word the comparison of the project it is given may use the network.
    pub asker: &'a dyn Fn(&Path) -> Asker,
    /// The folder that a person let this run use, a canonical path. It counts only while the spec's project is that very folder.
    pub folder: Option<&'a Path>,
    /// On whose word the certificate is written.
    pub consent: Consent<'a>,
    /// The policy file; the user's when `None`.
    pub policy: Option<PathBuf>,
    /// End the run when the process that started this one ends.
    pub with_parent: bool,
}

/// What came of a run beside its verdict.
pub struct Answers {
    /// The comparison, when one was made.
    pub compared: Option<Compared>,
    /// The declaration, or why there is none; `None` when none was asked for.
    pub declared: Option<Result<Declared, Refusal>>,
}

/// Carries out the run of the spec `text`, and records it. `told` gets the verdict as soon as the run has ended, before a comparison, which
/// can take minutes; what is in the trash, the run's own stage too, is then left to a process that deletes it. A signal to this process is
/// from here on a request to end the run, or what follows it: call it once in a process.
pub fn carry_out(
    text: Result<String, Refusal>,
    asked: &Asked,
    told: &mut dyn FnMut(&RunContext, &Verdict),
) -> Answers {
    let parsed: Option<RunSpec> = text
        .as_ref()
        .ok()
        .and_then(|t| serde_json::from_str(t).ok());
    let unreadable_is_secure = || {
        let text = text.as_ref();
        parsed.is_none() && text.is_ok_and(|t| journal::unreadable_asks_for_secure(t))
    };
    let secure = asked.secure || journal::secure_from_env() || unreadable_is_secure();
    let mut context = RunContext::mint(asked.entry, parsed.as_ref(), secure);
    // This process owns this run alone, so a signal to it is a request about this run.
    process::take_requests(asked.with_parent);
    context.owner_start = process::start_of(std::process::id());
    let cancelled = || process::asked().is_some();
    let project = parsed.as_ref().and_then(|spec| spec.project.as_deref());
    let is_project = |folder: &&Path| {
        let now = project.and_then(|project| project.canonicalize().ok());
        now.as_deref() == Some(folder)
    };
    context.allowed_once = asked.folder.filter(is_project).map(Path::to_owned);
    let policy = || {
        asked
            .policy
            .clone()
            .map_or_else(data::policy_path_from_env, Ok)
    };

    // The certificate's folder is for the certificate alone: the run does not get it.
    let once: Vec<PathBuf> = { context.allowed_once.iter().cloned() }
        .chain(match asked.consent {
            Consent::Shown(shown) => Some(shown.to_owned()),
            Consent::Own | Consent::Nobody => None,
        })
        .collect();
    // One that was shown another folder than this project's is known before the run. `declare` holds the folder to it again.
    let elsewhere = |shown: &Path| project.and_then(certificate::root).as_deref() != Some(shown);
    let unasked = asked.certificate.is_some()
        && !context.secure
        && match asked.consent {
            Consent::Own => false,
            Consent::Shown(shown) => elsewhere(shown),
            Consent::Nobody => true,
        };

    // What would leave the run without its declaration refuses it before it starts.
    let barred = match (&asked.certificate, &parsed, &text) {
        (Some(request), Some(spec), Ok(text)) if !unasked => {
            certificate::before_run(text, spec, request, context.secure, policy(), &once).err()
        }
        _ => None,
    };
    let ready = barred
        .clone()
        .map_or(text, Err)
        .and_then(|text| Ok((text, policy()?)));
    let ended = match ready {
        Ok((text, policy)) => crate::run::run_text(&text, &policy, &context, &process::asked),
        Err(refusal) => Verdict::refused(refusal, None, None).into(),
    };
    // Before it is told, so a reader that has closed the pipe still leaves a line.
    journal::record_ended(&context, parsed.as_ref(), &ended.verdict, ended.provenance);
    told(&context, &ended.verdict);
    // After the answer, whatever is still to be compared: nobody waits for the deletion.
    if let Ok(data) = data::data_dir() {
        trash::start_emptying(&data::canonical(&data));
    }

    // The run has ended, and let go of its slot. One with no project has no commit either, which the answer says.
    let project = project.unwrap_or(Path::new("/"));
    let for_certificate = asked.certificate.is_some()
        && barred.is_none()
        && !unasked
        && !cancelled()
        && certificate::may_have(&context.local_name);
    let compared = (asked.verify || for_certificate).then(|| {
        let offline = kept_offline(asked.offline, policy(), (asked.asker)(project));
        verify::of_user(&context.local_name, project, None, offline, &cancelled)
    });
    let declared = asked.certificate.as_ref().map(|request| {
        if let Some(refusal) = barred {
            return Err(refusal);
        }
        if unasked {
            // Where it can have none whatever they say, that is the reason.
            return Err(
                certificate::cannot(None, project, request).unwrap_or_else(certificate::unasked)
            );
        }
        let unread = || Refusal::unkeyed("there is no declaration: the spec could not be read");
        certificate::save(
            &context.local_name,
            project,
            request,
            Some(parsed.as_ref().ok_or_else(unread)?),
            context.secure,
            policy(),
            None,
            &once,
            asked.consent,
            &|| certificate::kept_of(compared.as_ref()),
            &cancelled,
        )
    });
    Answers { compared, declared }
}

/// Why a comparison asks no registry, if it does not: `is_offline` was asked for, or `policy` says so to `asker`.
pub fn kept_offline(
    is_offline: bool,
    policy: Result<PathBuf, Refusal>,
    asker: Asker,
) -> Option<Offline> {
    if is_offline {
        return Some(Offline::Requested);
    }
    policy.map_or(Some(Offline::Policy), |path| {
        verify::kept_offline(&path, asker)
    })
}
