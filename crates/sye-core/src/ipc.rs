use std::fmt;

use serde::{Deserialize, Serialize};

use crate::config::BreakType;
use crate::scheduler::StatusSnapshot;

pub const MAX_IPC_LINE_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcCommand {
    Status,
    Enable,
    Disable {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        minutes: Option<u64>,
    },
    TakeBreak {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<BreakType>,
    },
    OpenSettings,
    Restart,
    Quit,
    ClearInsights,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpcErrorCode {
    InvalidRequest,
    UnknownCommand,
    InvalidState,
    InternalError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    Status(StatusSnapshot),
    Error {
        code: IpcErrorCode,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcCodecError {
    LineTooLong { len: usize, max: usize },
    EmptyLine,
    Serialize(String),
    Deserialize(String),
}

impl fmt::Display for IpcCodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LineTooLong { len, max } => {
                write!(f, "IPC line exceeds limit ({len} > {max} bytes)")
            }
            Self::EmptyLine => write!(f, "IPC line is empty"),
            Self::Serialize(msg) => write!(f, "IPC serialize error: {msg}"),
            Self::Deserialize(msg) => write!(f, "IPC deserialize error: {msg}"),
        }
    }
}

impl std::error::Error for IpcCodecError {}

pub fn encode_line<T: Serialize>(msg: &T) -> Result<String, IpcCodecError> {
    let mut json =
        serde_json::to_string(msg).map_err(|err| IpcCodecError::Serialize(err.to_string()))?;
    json.push('\n');
    if json.len() > MAX_IPC_LINE_BYTES {
        return Err(IpcCodecError::LineTooLong {
            len: json.len(),
            max: MAX_IPC_LINE_BYTES,
        });
    }
    Ok(json)
}

#[expect(
    clippy::result_large_err,
    reason = "IpcResponse::Status carries InsightsSummary while decode_command preserves the wire response type"
)]
pub fn decode_command(line: &str) -> Result<IpcCommand, IpcResponse> {
    if line.len() > MAX_IPC_LINE_BYTES {
        return Err(IpcResponse::Error {
            code: IpcErrorCode::InvalidRequest,
            message: format!("IPC line exceeds {MAX_IPC_LINE_BYTES} bytes"),
        });
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err(IpcResponse::Error {
            code: IpcErrorCode::InvalidRequest,
            message: "empty IPC request".to_owned(),
        });
    }

    match serde_json::from_str::<IpcCommand>(trimmed) {
        Ok(cmd) => Ok(cmd),
        Err(err) => {
            let code = classify_command_error(trimmed);
            Err(IpcResponse::Error {
                code,
                message: err.to_string(),
            })
        }
    }
}

pub fn decode_response(line: &str) -> Result<IpcResponse, IpcCodecError> {
    if line.len() > MAX_IPC_LINE_BYTES {
        return Err(IpcCodecError::LineTooLong {
            len: line.len(),
            max: MAX_IPC_LINE_BYTES,
        });
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err(IpcCodecError::EmptyLine);
    }
    serde_json::from_str(trimmed).map_err(|err| IpcCodecError::Deserialize(err.to_string()))
}

#[derive(Deserialize)]
struct CmdProbe<'a> {
    #[serde(borrow)]
    cmd: std::borrow::Cow<'a, str>,
}

fn classify_command_error(trimmed: &str) -> IpcErrorCode {
    let Ok(probe) = serde_json::from_str::<CmdProbe<'_>>(trimmed) else {
        return IpcErrorCode::InvalidRequest;
    };
    match probe.cmd.as_ref() {
        "status" | "enable" | "disable" | "take_break" | "open_settings" | "restart" | "quit"
        | "clear_insights" => IpcErrorCode::InvalidRequest,
        _ => IpcErrorCode::UnknownCommand,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::SchedulerState;

    #[test]
    fn ipc_command_round_trip_all_variants() -> Result<(), Box<dyn std::error::Error>> {
        let commands = [
            IpcCommand::Status,
            IpcCommand::Enable,
            IpcCommand::Disable { minutes: None },
            IpcCommand::Disable { minutes: Some(30) },
            IpcCommand::TakeBreak { kind: None },
            IpcCommand::TakeBreak {
                kind: Some(BreakType::Short),
            },
            IpcCommand::TakeBreak {
                kind: Some(BreakType::Long),
            },
            IpcCommand::OpenSettings,
            IpcCommand::Restart,
            IpcCommand::Quit,
            IpcCommand::ClearInsights,
        ];

        for cmd in commands {
            let line = encode_line(&cmd)?;
            assert!(line.ends_with('\n'));
            assert_eq!(line.matches('\n').count(), 1);
            let decoded = match decode_command(&line) {
                Ok(c) => c,
                Err(resp) => return Err(format!("unexpected decode error: {resp:?}").into()),
            };
            assert_eq!(decoded, cmd);
        }
        Ok(())
    }

    #[test]
    fn ipc_status_snapshot_matches_cli_json_contract() -> Result<(), Box<dyn std::error::Error>> {
        let snapshot = StatusSnapshot {
            state: SchedulerState::Waiting,
            enabled: true,
            next_break_type: Some(BreakType::Short),
            next_break_name: Some("Blink your eyes".to_owned()),
            seconds_until_next_break: 420,
            consecutive_skips: 1,
            daemon_version: None,
            insights: None,
        };
        let value = serde_json::to_value(&snapshot)?;
        assert_eq!(value["state"], "waiting");
        assert_eq!(value["enabled"], true);
        assert_eq!(value["next_break_type"], "short");
        assert_eq!(value["next_break_name"], "Blink your eyes");
        assert_eq!(value["seconds_until_next_break"], 420);
        assert_eq!(value["consecutive_skips"], 1);
        assert!(value.get("daemon_version").is_none());
        assert!(value.get("insights").is_none());

        let line = encode_line(&IpcResponse::Status(snapshot.clone()))?;
        let decoded = decode_response(&line)?;
        assert_eq!(decoded, IpcResponse::Status(snapshot.clone()));

        let versioned = StatusSnapshot {
            daemon_version: Some("0.5.0".to_owned()),
            ..snapshot
        };
        let versioned_line = encode_line(&IpcResponse::Status(versioned.clone()))?;
        assert_eq!(
            decode_response(&versioned_line)?,
            IpcResponse::Status(versioned)
        );
        Ok(())
    }

    #[test]
    fn ipc_decode_handles_unknown_malformed_and_oversized_lines() {
        let unknown = decode_command(r#"{"cmd":"reboot"}"#);
        assert!(matches!(
            unknown,
            Err(IpcResponse::Error {
                code: IpcErrorCode::UnknownCommand,
                ..
            })
        ));

        let malformed = decode_command("{bad json");
        assert!(matches!(
            malformed,
            Err(IpcResponse::Error {
                code: IpcErrorCode::InvalidRequest,
                ..
            })
        ));

        let oversized = "a".repeat(MAX_IPC_LINE_BYTES + 1);
        assert!(matches!(
            decode_command(&oversized),
            Err(IpcResponse::Error {
                code: IpcErrorCode::InvalidRequest,
                ..
            })
        ));
        assert!(matches!(
            decode_response(&oversized),
            Err(IpcCodecError::LineTooLong { .. })
        ));
    }

    #[test]
    fn ipc_codec_round_trip_and_error_classification_property()
    -> Result<(), Box<dyn std::error::Error>> {
        let cmds = [
            IpcCommand::Status,
            IpcCommand::Enable,
            IpcCommand::Disable { minutes: None },
            IpcCommand::Disable { minutes: Some(0) },
            IpcCommand::Disable {
                minutes: Some(1440),
            },
            IpcCommand::TakeBreak { kind: None },
            IpcCommand::TakeBreak {
                kind: Some(BreakType::Short),
            },
            IpcCommand::TakeBreak {
                kind: Some(BreakType::Long),
            },
            IpcCommand::OpenSettings,
            IpcCommand::Restart,
            IpcCommand::Quit,
            IpcCommand::ClearInsights,
        ];
        for cmd in &cmds {
            let line = encode_line(cmd)?;
            assert!(line.ends_with('\n'));
            assert!(line.len() <= MAX_IPC_LINE_BYTES);
            let decoded = decode_command(&line).map_err(|e| format!("unexpected error: {e:?}"))?;
            assert_eq!(&decoded, cmd);
        }

        let responses = [
            IpcResponse::Ok { message: None },
            IpcResponse::Ok {
                message: Some("ok".to_owned()),
            },
            IpcResponse::Status(StatusSnapshot {
                state: SchedulerState::Waiting,
                enabled: true,
                next_break_type: Some(BreakType::Short),
                next_break_name: Some("Blink".to_owned()),
                seconds_until_next_break: 60,
                consecutive_skips: 0,
                daemon_version: Some("0.8.1".to_owned()),
                insights: None,
            }),
            IpcResponse::Error {
                code: IpcErrorCode::InvalidRequest,
                message: "bad".to_owned(),
            },
        ];
        for resp in &responses {
            let line = encode_line(resp)?;
            assert!(line.ends_with('\n'));
            assert!(line.len() <= MAX_IPC_LINE_BYTES);
            assert_eq!(&decode_response(&line)?, resp);
        }

        // Known command with invalid payload -> InvalidRequest; unknown command -> UnknownCommand.
        assert!(matches!(
            decode_command(r#"{"cmd":"disable","minutes":"nope"}"#),
            Err(IpcResponse::Error {
                code: IpcErrorCode::InvalidRequest,
                ..
            })
        ));
        assert!(matches!(
            decode_command(r#"{"cmd":"not_a_cmd"}"#),
            Err(IpcResponse::Error {
                code: IpcErrorCode::UnknownCommand,
                ..
            })
        ));

        // Exact MAX_IPC_LINE_BYTES boundary (16384 valid, 16385 rejected), encode_line LineTooLong, and EmptyLine.
        let prefix = r#"{"status":"ok","message":""#;
        let suffix = "\"}\n";
        let max_msg_len = MAX_IPC_LINE_BYTES - prefix.len() - suffix.len();
        let exact_resp = IpcResponse::Ok {
            message: Some("a".repeat(max_msg_len)),
        };
        let exact_line = encode_line(&exact_resp)?;
        assert_eq!(exact_line.len(), MAX_IPC_LINE_BYTES);
        assert_eq!(decode_response(&exact_line)?, exact_resp);

        let too_long_resp = IpcResponse::Ok {
            message: Some("a".repeat(max_msg_len + 1)),
        };
        assert!(matches!(
            encode_line(&too_long_resp),
            Err(IpcCodecError::LineTooLong { len, max }) if len == MAX_IPC_LINE_BYTES + 1 && max == MAX_IPC_LINE_BYTES
        ));
        assert!(matches!(
            decode_response("   \n"),
            Err(IpcCodecError::EmptyLine)
        ));
        Ok(())
    }

    #[test]
    fn ipc_clear_insights_wire_format_and_legacy_status_snapshot_deserialization()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::insights::InsightsSummary;

        let encoded = encode_line(&IpcCommand::ClearInsights)?;
        assert_eq!(encoded, "{\"cmd\":\"clear_insights\"}\n");
        let decoded = decode_command(&encoded)
            .map_err(|err| format!("failed to decode clear_insights: {err:?}"))?;
        assert_eq!(decoded, IpcCommand::ClearInsights);

        let legacy_json = r#"{"state":"waiting","enabled":true,"next_break_type":"short","next_break_name":"Blink","seconds_until_next_break":420,"consecutive_skips":1}"#;
        let legacy: StatusSnapshot = serde_json::from_str(legacy_json)?;
        assert_eq!(legacy.insights, None);
        assert_eq!(legacy.daemon_version, None);
        assert_eq!(legacy.seconds_until_next_break, 420);

        let with_insights = StatusSnapshot {
            insights: Some(InsightsSummary {
                today_completed: 3,
                today_short_completed: 2,
                today_long_completed: 1,
                today_skipped: 1,
                today_postponed: 0,
                today_rest_secs: 330,
                total_rest_secs: 1200,
                total_completed: 10,
            }),
            ..legacy
        };
        let line = encode_line(&IpcResponse::Status(with_insights.clone()))?;
        assert_eq!(decode_response(&line)?, IpcResponse::Status(with_insights));
        Ok(())
    }
}
