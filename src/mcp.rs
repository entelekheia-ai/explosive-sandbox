// SPDX-License-Identifier: Apache-2.0
//! The MCP server: `sandbox_run` and `sandbox_validate` over stdio, built on the same functions the
//! CLI calls, so a spec gives the same answer whichever way it arrives.

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData, ServerHandler, ServiceExt, tool, tool_handler, tool_router};

use crate::spec::RunSpec;

/// The server's state: only the tool table; policy and data directory are read per call.
#[derive(Clone)]
struct Sandbox {
    tool_router: ToolRouter<Self>,
}

/// Runs `job` on a thread that may block: a run waits for a queue slot and for the sandbox.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ErrorData> {
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|e| ErrorData::internal_error(format!("the run's thread failed: {e}"), None))
}

/// The spec as the CLI reads it: text, so both entrances share one parser and one schema pass.
fn spec_text(spec: &RunSpec) -> Result<String, ErrorData> {
    serde_json::to_string(spec)
        .map_err(|e| ErrorData::internal_error(format!("cannot serialize the spec: {e}"), None))
}

#[tool_router]
impl Sandbox {
    fn new() -> Self {
        Sandbox {
            tool_router: Self::tool_router(),
        }
    }

    /// Runs a command in a disposable, memory-capped sandbox and returns the verdict.
    #[tool(
        name = "sandbox_run",
        description = "Run a command in a disposable sandbox under a memory ceiling and get a typed verdict of how it ended (exit_zero, exit_nonzero, timeout, oom, signal or refused). Limits can only be tightened below the user's policy; a looser request is refused naming the policy key. A verdict whose kind is refused is a result, not a tool error."
    )]
    async fn sandbox_run(
        &self,
        Parameters(spec): Parameters<RunSpec>,
    ) -> Result<CallToolResult, ErrorData> {
        let text = spec_text(&spec)?;
        let verdict = blocking(move || match crate::data::policy_path_from_env() {
            Ok(policy) => crate::run::run_text(&text, &policy),
            Err(refusal) => crate::verdict::Verdict::refused(refusal, None, None),
        })
        .await?;
        let value = serde_json::to_value(verdict)
            .map_err(|e| ErrorData::internal_error(format!("cannot serialize: {e}"), None))?;
        Ok(CallToolResult::structured(value))
    }

    /// Checks a run spec against the user's policy without running it.
    #[tool(
        name = "sandbox_validate",
        description = "Check a run spec against the user's policy without running it. Returns {ok: true, resolved} with every default filled, or {ok: false, refusal} naming the policy key."
    )]
    async fn sandbox_validate(
        &self,
        Parameters(spec): Parameters<RunSpec>,
    ) -> Result<CallToolResult, ErrorData> {
        let text = spec_text(&spec)?;
        let value = blocking(move || {
            let resolved = crate::data::policy_path_from_env()
                .and_then(|policy| crate::validate_text(&text, &policy))
                .map(|(_, resolved)| resolved);
            crate::validate_output(resolved).0
        })
        .await?;
        Ok(CallToolResult::structured(value))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Sandbox {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(
            "Runs untrusted code in a disposable sandbox. Call sandbox_validate to see what a spec resolves to, sandbox_run to run it.",
        )
    }
}

/// Serves the two tools on standard input and output until the client closes them.
///
/// Errors with a message when the transport cannot start or ends abnormally. Nothing but protocol
/// frames is written to standard output.
pub async fn serve() -> Result<(), String> {
    let service = Sandbox::new()
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| format!("cannot start the MCP server: {e}"))?;
    service
        .waiting()
        .await
        .map(|_| ())
        .map_err(|e| format!("the MCP server ended abnormally: {e}"))
}
