//! Exercise report storage through the MCP server's standard streams.

#[cfg(test)]
mod tests {
  use std::env;
  use std::error::Error;
  use std::fs;
  use std::io::Write as _;
  use std::path::Path;
  use std::process;
  use std::process::Command;
  use std::process::Stdio;

  use serde_json::Value;
  use serde_json::json;

  /// Preserve process, file, and protocol failures in the test result.
  type TestResult<Output = ()> = Result<Output, Box<dyn Error>>;

  /// Send chunks through the deployed protocol and verify each response id.
  fn write_report(directory: Option<&Path>, chunks: &[&str]) -> TestResult<Vec<Value>> {
    let mut server = Command::new(env!("CARGO_BIN_EXE_app"));
    let key = "KIRO_INSPECTOR_REPORT_DIR";
    let configured = match directory {
      Some(path) => server.env(key, path),
      None => server.env_remove(key),
    };
    let mut child = configured
      .arg("mcp-server")
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .spawn()?;
    let written = chunks.iter().enumerate().try_for_each(|(id, content)| -> TestResult {
      let input = child.stdin.as_mut().ok_or("missing MCP input stream")?;
      let request = json!({
        "jsonrpc":"2.0","id":id,"method":"tools/call",
        "params":{"name":"write_report","arguments":{"name":"../../evil","content":content}}
      });
      writeln!(input, "{request}")?;
      Ok(())
    });
    let output = child.wait_with_output()?;
    written?;
    if !output.status.success() {
      return Err(format!("mcp-server exited with {}", output.status).into());
    }
    let responses = str::from_utf8(&output.stdout)?
      .lines()
      .map(serde_json::from_str::<Value>)
      .collect::<Result<Vec<_>, _>>()?;
    if responses.len() != chunks.len() {
      return Err(format!("expected {} responses, got {}", chunks.len(), responses.len()).into());
    }
    for (id, response) in responses.iter().enumerate() {
      if response.get("id") != Some(&json!(id)) {
        return Err(format!("expected response id {id}, got {response}").into());
      }
    }
    Ok(responses)
  }

  #[test]
  fn write_report_requires_a_configured_directory() -> TestResult {
    let responses = write_report(None, &["<html></html>"])?;
    let response = responses.first().ok_or("missing rejection")?;
    let expected = json!({"isError":true,"content":[{"type":"text","text":"write_report is not available in this context (no report directory configured)"}]});
    if response.get("result") != Some(&expected) {
      return Err(format!("expected {expected}, got {response}").into());
    }
    Ok(())
  }

  #[test]
  fn write_report_appends_to_a_sanitized_file_in_the_configured_directory() -> TestResult {
    let directory = env::temp_dir().join(format!("mcp-write-report-test-{}", process::id()));
    fs::create_dir_all(&directory)?;
    let chunks = ["<!DOCTYPE html>", "<html>\u{2713}</html>"];
    let responses = write_report(Some(&directory), &chunks)?;
    for (response, chunk) in responses.iter().zip(chunks) {
      if response.pointer("/result/isError") == Some(&Value::Bool(true)) {
        return Err(format!("unexpected write failure: {response}").into());
      }
      let text = response
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .ok_or("missing write receipt")?;
      let receipt: Value = serde_json::from_str(text)?;
      let expected = json!({"fileName":"evil.html","bytesWritten":chunk.len()});
      if receipt != expected {
        return Err(format!("expected {expected}, got {receipt}").into());
      }
    }
    let contents = fs::read_to_string(directory.join("evil.html"))?;
    let expected = chunks.concat();
    fs::remove_dir_all(&directory)?;
    if contents != expected {
      return Err(format!("expected {expected}, got {contents}").into());
    }
    Ok(())
  }
}
