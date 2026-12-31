use super::{Hive, HiveError, HivectlClient, STILL_STARTING};

impl HivectlClient {
    pub(super) fn set_profile_tool(&self, name: &str, tool: Option<&str>) -> Result<(), HiveError> {
        crate::join::validate_hive_name(name)?;
        if !self.capabilities()?.hivectl_set_ai_tool {
            return Err(HiveError::CapabilityMissing {
                capability: "hives.set_ai_tool".to_string(),
                fallback: "choose the saved tool or add a relay for another tool".to_string(),
            });
        }
        let status = self.relay_status(name)?;
        if status.status != "stopped" || status.idle_reason.as_deref() == Some(STILL_STARTING) {
            return Err(HiveError::Other(
                "Stop the hive's own relay on Status before changing its saved AI tool".to_string(),
            ));
        }
        let mut args = vec!["hives", "set", name, "-o", "json"];
        match tool {
            Some(tool) => {
                // hivectl refuses a backend it has not checked on this
                // machine, which joining a hive does not do, so ask for that
                // check first, and put its refusal in words.
                let backend = crate::tools::backend_of(tool);
                if let Some(program) = self.missing_backend_program(backend) {
                    return Err(HiveError::Other(format!(
                        "hivectl saves an AI tool on a hive's profile only for one that is installed on this computer, and it did not find {program}. Install it, then change the saved tool again"
                    )));
                }
                args.extend(["--backend", backend, "--model", "", "--effort", ""]);
            }
            None => args.push("--clear-ai-tool"),
        }
        self.run_checked(&args)
    }
}
