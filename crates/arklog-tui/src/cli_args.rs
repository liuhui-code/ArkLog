const MAIN_HELP: &str = "\
Usage: arklog [COMMAND]

Run without a command to open the terminal UI.

Commands:
  devices   List HDC devices and connection status
  logs      Stream logs from all online devices
  query     Query one device in a running ArkLog session
  update    Check for updates and replace this executable

Options:
  --mcp       Serve the MCP interface over standard input/output
  -h, --help  Print help

Run arklog <command> --help for command-specific options.";

const DEVICES_HELP: &str = "\
Usage: arklog devices [--json]

List HDC devices and connection status.

  --json      Write a JSON array
  -h, --help  Print help";

const LOGS_HELP: &str = "\
Usage: arklog logs [--format text|jsonl]

Stream all online HDC devices. Newly online devices join automatically.
Each record identifies its source device. Press Ctrl+C to stop the group.

  --format    Output format, defaults to text
  -h, --help  Print help";

const QUERY_HELP: &str = "\
Usage: arklog query --device <ID> --start <TIME> --end <TIME> [--limit <N>] [--cursor <TOKEN>]

Read one device's captured HiLog from a running ArkLog session as JSONL.
Run arklog devices for device IDs. TIME accepts Unix milliseconds or a
calendar date/time (including RFC 3339). Both bounds are inclusive.
Calendar bounds require a year. Without an offset, bounds use the collector's
local timezone or its ARKLOG_LOG_UTC_OFFSET setting (for example +08:00).
Pages are sorted newest first. Logs with the same timestamp retain capture order.

  --limit     Records per page, defaults to 100 (range 1–1000)
  --cursor    Continue with the next_cursor value printed to stderr
              using the same device and time range

Set ARKLOG_MCP_PORT on the collector to enable local queries, and use the
same port on the client. The client defaults to 38765.

Example:
  arklog query --device A --start 2026-12-18T10:00:00Z --end 2026-12-18T10:05:00Z";

pub(crate) enum Command {
    Help(&'static str),
    Devices {
        json: bool,
    },
    Logs {
        jsonl: bool,
    },
    Query {
        device: String,
        start: String,
        end: String,
        limit: usize,
        cursor: Option<String>,
    },
}

pub(crate) fn parse(args: &[String]) -> Result<Option<Command>, String> {
    let Some((name, args)) = args.split_first() else {
        return Ok(None);
    };
    let name = name.as_str();
    if matches!(
        name,
        "update" | "--mcp" | "--memory-probe" | "--windows-terminal" | "--windows-terminal-child"
    ) {
        return Ok(None);
    }
    let help_requested = matches!(args, [option] if option == "--help" || option == "-h");
    let command = match (name, args, help_requested) {
        ("--help" | "-h", [], _) => Command::Help(MAIN_HELP),
        ("devices", _, true) => Command::Help(DEVICES_HELP),
        ("logs", _, true) => Command::Help(LOGS_HELP),
        ("query", _, true) => Command::Help(QUERY_HELP),
        ("devices", [], _) => Command::Devices { json: false },
        ("devices", [flag], _) if flag == "--json" => Command::Devices { json: true },
        ("logs", [], _) => Command::Logs { jsonl: false },
        ("logs", [flag, format], _)
            if flag == "--format" && matches!(format.as_str(), "text" | "jsonl") =>
        {
            Command::Logs {
                jsonl: format == "jsonl",
            }
        }
        ("query", args, _) => parse_query(args)?,
        ("devices" | "logs", _, _) => {
            return Err(format!("Invalid {name} options. Run arklog {name} --help."));
        }
        _ => return Err(format!("Unknown command: {name}. Run arklog --help.")),
    };
    Ok(Some(command))
}

fn parse_query(args: &[String]) -> Result<Command, String> {
    let mut device = None;
    let mut start = None;
    let mut end = None;
    let mut limit = None;
    let mut cursor = None;
    let mut pairs = args.chunks_exact(2);
    for pair in &mut pairs {
        let target = match pair[0].as_str() {
            "--device" => &mut device,
            "--start" => &mut start,
            "--end" => &mut end,
            "--limit" => &mut limit,
            "--cursor" => &mut cursor,
            flag => return Err(format!("Unknown option {flag}. Run arklog query --help.")),
        };
        if target.is_some() || pair[1].trim().is_empty() || pair[1].starts_with("--") {
            return Err(format!(
                "Invalid value for {}. Run arklog query --help.",
                pair[0]
            ));
        }
        *target = Some(pair[1].clone());
    }
    let (Some(device), Some(start), Some(end), []) = (device, start, end, pairs.remainder()) else {
        return Err("Use --device, --start and --end once each. Run arklog query --help.".into());
    };
    let limit = match limit {
        None => arklog::DEFAULT_CLI_QUERY_PAGE_SIZE,
        Some(value) => value
            .parse::<usize>()
            .ok()
            .filter(|limit| (1..=arklog::MAX_CLI_QUERY_PAGE_SIZE).contains(limit))
            .ok_or_else(|| {
                format!(
                    "--limit must be an integer from 1 to {}. Run arklog query --help.",
                    arklog::MAX_CLI_QUERY_PAGE_SIZE
                )
            })?,
    };
    Ok(Command::Query {
        device,
        start,
        end,
        limit,
        cursor,
    })
}
