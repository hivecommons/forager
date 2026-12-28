//! The AI tools Forager can lend. A tool has one entry here and one in
//! `ui/ai-tool.ts`, which has what the window says about it;
//! `ui/tool-list.test.ts` holds the two lists together.

/// The AI tool Forager lends when the contributor has chosen none: Claude
/// Code, by the name hivectl has for it.
pub const DEFAULT_TOOL: &str = "claude";

/// Google's Antigravity CLI, by the name hivectl has for it.
pub const AGY_TOOL: &str = "agy";

/// One AI tool Forager can lend.
#[derive(Debug)]
pub struct Tool {
    /// Forager's name for it, in the settings and between the service and
    /// the window. It never changes once a release has it.
    pub name: &'static str,
    /// hivectl's name for what runs it (`AGENT_BACKEND`).
    pub backend: &'static str,
    /// Where the contributor signs in to it.
    pub sign_in: SignIn,
    /// Whether hive can read how much of its usage is left.
    pub usage: Usage,
    /// The models Forager offers, newest first, by the names the tool takes.
    /// This is the only list; a hive is asked which of them it accepts
    /// ([`crate::join::offered_models_for`]). A model that is not here can be
    /// typed.
    pub models: &'static [&'static str],
    /// Whether the name of one of its models ends in the effort it runs at.
    /// The window has the same rule (`effortInName` in `ui/ai-tool.ts`).
    pub effort_in_name: bool,
    /// Whether it chooses its model and effort itself. Then it is given
    /// neither, and a hive is asked about it without them. The window has the
    /// same rule (`choosesModel` in `ui/ai-tool.ts`).
    pub chooses_model: bool,
}

/// Where the contributor signs in to an AI tool.
#[derive(Debug, PartialEq, Eq)]
pub enum SignIn {
    /// In Forager, which checks it before a start.
    Forager,
    /// Inside the relay's container, after the start. A relay without a usage
    /// reading is kept, held, until there is one.
    Container,
    /// In the tool's own program on this computer, before the start. hivectl
    /// hands the sign-in on to the relay's container.
    Computer {
        /// What to run in a terminal.
        command: &'static str,
    },
    /// With the contributor's GitHub sign-in, which Forager checks before a
    /// start and hivectl gives every relay's container.
    GitHub,
    /// With a key, an address or both, given in Preferences before the start.
    /// There is no sign-in: whoever runs the server bills the key.
    Preferences { key: Key, address: Address },
}

/// The API key a tool is given.
#[derive(Debug, PartialEq, Eq)]
pub struct Key {
    /// The variable it is for, one of [`crate::keys::KEY_NAMES`].
    pub name: &'static str,
    /// Whether the tool cannot work without one.
    pub required: bool,
}

/// The address of the server a tool uses, which hivectl reads from
/// `HIVE_LITELLM_ENDPOINT`.
#[derive(Debug, PartialEq, Eq)]
pub enum Address {
    /// It is always the same one.
    Fixed(&'static str),
    /// The contributor's own server, given in Preferences.
    Asked,
    /// The tool knows it itself.
    Known,
}

/// Whether hive can read how much of a tool's usage is left.
#[derive(Debug, PartialEq, Eq)]
pub enum Usage {
    /// It can: Forager keeps the contributor's share, and a relay without a
    /// reading takes no task.
    Readable {
        /// Why a relay that did start gives none, if the tool has a cause of
        /// its own.
        no_reading: Option<&'static str>,
    },
    /// It cannot: a relay takes a number of new tasks and then ends
    /// ([`crate::settings::Settings::task_limit`]).
    NotReadable,
}

/// The variable of a key that Claude Code sends as a bearer token. It sends the
/// one in `ANTHROPIC_API_KEY` as `x-api-key`.
pub const BEARER_KEY: &str = "ANTHROPIC_AUTH_TOKEN";

/// Claude Code first, then by the label the window has for them.
pub const TOOLS: &[Tool] = &[
    Tool {
        name: DEFAULT_TOOL,
        backend: "claude",
        sign_in: SignIn::Forager,
        usage: Usage::Readable { no_reading: None },
        models: &[
            "claude-opus-5-6",
            "claude-sonnet-5-6",
            "claude-fable-5-2",
            "claude-haiku-5-5",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
        ],
        effort_in_name: false,
        chooses_model: false,
    },
    // The name of an agy model ends in the effort it runs at.
    Tool {
        name: AGY_TOOL,
        backend: "agy",
        sign_in: SignIn::Container,
        usage: Usage::Readable { no_reading: None },
        models: &[
            "gemini-helium-high",
            "gemini-helium-medium",
            "gemini-4-neon-high",
            "gemini-4-neon-medium",
            "gemini-4-hydrogen-high",
            "claude-opus-5-5-high",
            "claude-opus-5-5-medium",
            "claude-sonnet-5-5-high",
        ],
        effort_in_name: true,
        chooses_model: false,
    },
    // IBM Bob. A `--model` ends it with an error, so hive passes none, but its
    // relay would tell the hub that Bob works with the model and effort it was
    // given. Without them the relay reads the model from Bob's own recording.
    Tool {
        name: "bob",
        backend: "bob",
        sign_in: SignIn::Preferences {
            key: Key {
                name: "BOB_API_KEY",
                required: true,
            },
            address: Address::Known,
        },
        usage: Usage::NotReadable,
        models: &[],
        effort_in_name: false,
        chooses_model: true,
    },
    // hivectl gives the relay the entry of the chosen model's provider from
    // ~/.cline/data/settings/providers.json, and refuses a sign-in with an
    // account there. A model is provider/model, with Cline's own names for the
    // providers. These are in the list of cline 3.0.77, the one hive runs.
    Tool {
        name: "cline",
        backend: "cline",
        sign_in: SignIn::Computer {
            command: "cline auth",
        },
        usage: Usage::NotReadable,
        models: &[
            "anthropic/claude-opus-5-5",
            "anthropic/claude-sonnet-5-5",
            "openai-native/gpt-6.3-astra",
            "openai-native/gpt-6.2-sol",
        ],
        effort_in_name: false,
        chooses_model: false,
    },
    // The models are those Codex itself lists, as hive has them in
    // codexStaticModels (src/pkg/dashboard/cli_models.go).
    Tool {
        name: "codex",
        backend: "codex",
        sign_in: SignIn::Computer {
            command: "codex login --device-auth",
        },
        usage: Usage::Readable {
            no_reading: Some(
                "Codex says how much is left only for a ChatGPT sign-in, not for an API key",
            ),
        },
        models: &[
            "gpt-6.3-astra",
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gpt-6.1-terra",
            "gpt-6.1-sol",
            "gpt-6-luna",
            "gpt-5.5",
        ],
        effort_in_name: false,
        chooses_model: false,
    },
    // hive can read what is left only when it is told the plan's allowance
    // (HIVE_CONTRIBUTOR_COPILOT_MONTHLY_ALLOWANCE). The models are some of hive's
    // copilotStaticModels (src/pkg/dashboard/cli_models.go), by Copilot's own
    // names: claude-opus-5.5, not claude-opus-5-5.
    Tool {
        name: "copilot",
        backend: "copilot",
        sign_in: SignIn::GitHub,
        usage: Usage::NotReadable,
        models: &[
            "claude-opus-5.5",
            "claude-sonnet-5.5",
            "claude-haiku-5.5",
            "gpt-6.2-sol",
            "gpt-6.1-sol",
            "gpt-6.1-terra",
            "gemini-3.8-flash",
        ],
        effort_in_name: false,
        chooses_model: false,
    },
    // hivectl copies ~/.config/goose. Of the plans goose can use, that has only
    // the ChatGPT one (chatgpt_codex/tokens.json): goose keeps its other
    // secrets in the desktop's password store. So the models are ones goose
    // lists for that plan, as Codex has them.
    Tool {
        name: "goose",
        backend: "goose",
        sign_in: SignIn::Computer {
            command: "goose configure",
        },
        usage: Usage::NotReadable,
        models: &[
            "gpt-6.3-astra",
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gpt-6.1-terra",
            "gpt-6.1-sol",
            "gpt-6-luna",
            "gpt-5.5",
        ],
        effort_in_name: false,
        chooses_model: false,
    },
    // Claude Code with the contributor's own LiteLLM proxy. The models are
    // whatever that proxy calls them, so there are none to offer.
    Tool {
        name: "litellm",
        backend: "litellm",
        sign_in: SignIn::Preferences {
            key: Key {
                name: "ANTHROPIC_API_KEY",
                required: false,
            },
            address: Address::Asked,
        },
        usage: Usage::NotReadable,
        models: &[],
        effort_in_name: false,
        chooses_model: false,
    },
    // Claude Code with the contributor's own llm-d, whose endpoint picker takes
    // Anthropic's messages API and has vLLM answer it. A gateway in front of it
    // asks for a bearer token.
    Tool {
        name: "llm-d",
        backend: "litellm",
        sign_in: SignIn::Preferences {
            key: Key {
                name: "ANTHROPIC_AUTH_TOKEN",
                required: false,
            },
            address: Address::Asked,
        },
        usage: Usage::NotReadable,
        models: &[],
        effort_in_name: false,
        chooses_model: false,
    },
    // Oh My Pi takes a model as provider/model. hivectl copies the sign-ins of
    // that provider from ~/.omp. openai-codex is a ChatGPT plan, and anthropic a
    // Claude plan or an API key.
    Tool {
        name: "omp",
        backend: "omp",
        sign_in: SignIn::Computer { command: "omp" },
        usage: Usage::NotReadable,
        models: &[
            "anthropic/claude-opus-5-6",
            "anthropic/claude-sonnet-5-6",
            "openai-codex/gpt-6.3-astra",
            "openai-codex/gpt-6.2-sol",
        ],
        effort_in_name: false,
        chooses_model: false,
    },
    // hivectl copies ~/.openhands, where OpenHands keeps the one provider and
    // key it was set up with. hive gives it the chosen model in place of the one
    // saved there. A model is provider/model, by LiteLLM's names. These are ones
    // OpenHands 1.16.0 lists itself, the version hive runs.
    Tool {
        name: "openhands",
        backend: "openhands",
        sign_in: SignIn::Computer {
            command: "openhands",
        },
        usage: Usage::NotReadable,
        models: &[
            "anthropic/claude-opus-4-7",
            "anthropic/claude-sonnet-4-6",
            "openai/gpt-5.5",
            "openai/gpt-5.4",
        ],
        effort_in_name: false,
        chooses_model: false,
    },
    // Claude Code with OpenRouter in place of Anthropic. Claude Code adds
    // /v1/messages to the address itself.
    Tool {
        name: "openrouter",
        backend: "litellm",
        sign_in: SignIn::Preferences {
            key: Key {
                name: "ANTHROPIC_API_KEY",
                required: true,
            },
            address: Address::Fixed("https://openrouter.ai/api"),
        },
        usage: Usage::NotReadable,
        models: &[
            "anthropic/claude-opus-5.6",
            "anthropic/claude-sonnet-5.6",
            "openai/gpt-6.2-sol",
        ],
        effort_in_name: false,
        chooses_model: false,
    },
    // Pi takes a model as provider/model, and does not start without one.
    Tool {
        name: "pi",
        backend: "pi",
        sign_in: SignIn::Computer { command: "pi" },
        usage: Usage::NotReadable,
        models: &[
            "anthropic/claude-opus-5-6",
            "anthropic/claude-sonnet-5-6",
            "openai/gpt-6.3-astra",
            "openai/gpt-6.2-sol",
        ],
        effort_in_name: false,
        chooses_model: false,
    },
    // Claude Code with the contributor's own vLLM server, which has Anthropic's
    // messages API. It takes the key of its --api-key only as a bearer token.
    Tool {
        name: "vllm",
        backend: "litellm",
        sign_in: SignIn::Preferences {
            key: Key {
                name: "ANTHROPIC_AUTH_TOKEN",
                required: false,
            },
            address: Address::Asked,
        },
        usage: Usage::NotReadable,
        models: &[],
        effort_in_name: false,
        chooses_model: false,
    },
];

/// The tool called `name`, if Forager can lend it.
pub fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|tool| tool.name == name)
}

/// Forager's name for the tool hivectl calls `backend`. A backend Forager
/// cannot lend keeps hivectl's name. Several tools can share a backend; which
/// of them a relay was added with, hivectl does not say, so Forager records it
/// ([`crate::settings::Settings::relay_tool`]). A relay without that record was
/// added when OpenRouter was the only tool with the backend `litellm`.
pub fn name_of_backend(backend: &str) -> &str {
    match backend {
        "litellm" => "openrouter",
        _ => TOOLS.iter().find(|tool| tool.backend == backend).map_or(backend, |tool| tool.name),
    }
}

/// Forager's names for the tools hivectl calls `backend`, or hivectl's name when
/// Forager cannot lend it. None for an empty name.
pub fn names_of_backend(backend: &str) -> Vec<String> {
    let known: Vec<String> =
        TOOLS.iter().filter(|tool| tool.backend == backend).map(|tool| tool.name.to_string()).collect();
    if known.is_empty() && !backend.is_empty() { vec![backend.to_string()] } else { known }
}

/// Whether hivectl has the same name for the tool called `name` and for
/// another one.
pub fn shares_backend(name: &str) -> bool {
    let backend = backend_of(name);
    TOOLS.iter().any(|tool| tool.backend == backend && tool.name != name)
}

/// The address of the tool called `name`, if it is always the same one.
pub fn fixed_address(name: &str) -> Option<&'static str> {
    match find(name)?.sign_in {
        SignIn::Preferences { address: Address::Fixed(address), .. } => Some(address),
        _ => None,
    }
}

/// Whether the contributor gives the address of the tool called `name`.
pub fn asks_address(name: &str) -> bool {
    find(name).is_some_and(|tool| {
        matches!(tool.sign_in, SignIn::Preferences { address: Address::Asked, .. })
    })
}

/// The variable of the key the tool called `name` cannot work without.
pub fn required_key(name: &str) -> Option<&'static str> {
    match &find(name)?.sign_in {
        SignIn::Preferences { key, .. } if key.required => Some(key.name),
        _ => None,
    }
}

/// The variable of the key the tool called `name` also works without.
pub fn optional_key(name: &str) -> Option<&'static str> {
    match &find(name)?.sign_in {
        SignIn::Preferences { key, .. } if !key.required => Some(key.name),
        _ => None,
    }
}

/// The first hivectl that starts the tool called `name` as it has to, for one
/// that needs a later release than the others.
pub fn min_hivectl(name: &str) -> Option<&'static str> {
    match backend_of(name) {
        // The first one that knows it.
        "cline" => Some("6.431.1"),
        // An older one copies earlier conversations for the relay too.
        "openhands" => Some("6.441.0"),
        // From this one on hivectl uses the address it is given at a start. An
        // older one puts an address that hive's own setup saved on this computer
        // before it, and would send the API key there.
        "litellm" => Some("6.438.2"),
        _ => None,
    }
}

/// The models Forager offers for the tool called `name`.
pub fn models_for(name: &str) -> &'static [&'static str] {
    find(name).map_or(&[], |tool| tool.models)
}

/// Whether the tool called `name` chooses its model and effort itself.
pub fn chooses_model(name: &str) -> bool {
    find(name).is_some_and(|tool| tool.chooses_model)
}

/// Whether the effort chosen in Forager reaches the tool called `name`. hive
/// passes none to these: they keep the effort of their own setup. The window
/// has the same list (`ownEffort` in `ui/ai-tool.ts`).
pub fn takes_effort(name: &str) -> bool {
    let own = ["goose", "litellm", "llm-d", "openhands", "openrouter", "pi", "vllm"];
    !own.contains(&name)
}

/// The effort the tool called `name` is given for `effort`. One that keeps its
/// own is given none: its relay tells the hive that the effort is not known,
/// and the hive has to be asked the same. Cline has no `max`,
/// and hive's runner for it ends every task that asks for one it does not have.
pub fn effort_for<'a>(name: &str, effort: &'a str) -> &'a str {
    match (name, effort) {
        ("cline", "max") => "xhigh",
        _ if !takes_effort(name) => "",
        _ => effort,
    }
}

/// hivectl's name for what runs the tool called `name`.
pub fn backend_of(name: &str) -> &str {
    find(name).map_or(name, |tool| tool.backend)
}

/// Whether the tool called `name` is signed in to inside its relay's
/// container.
pub fn signs_in_in_container(name: &str) -> bool {
    find(name).is_some_and(|tool| tool.sign_in == SignIn::Container)
}

/// Whether hive can read how much is left of the usage of the tool called
/// `name`. One Forager does not know counts as readable, the stricter of the
/// two.
pub fn usage_is_readable(name: &str) -> bool {
    find(name).is_none_or(|tool| tool.usage != Usage::NotReadable)
}

/// Every tool's name, for a message.
pub fn names() -> String {
    TOOLS.iter().map(|tool| tool.name).collect::<Vec<_>>().join(", ")
}
