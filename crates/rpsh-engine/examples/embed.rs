//! Run a trusted script in a fresh session and capture formatted output.
use rpsh_engine::{Engine, EngineError};

fn main() -> Result<(), EngineError> {
    let mut engine = Engine::new();
    let mut output = Vec::new();
    let status = engine.run_script("$x = 6; $x * 7", &mut output)?;
    assert_eq!(status, 0);
    assert_eq!(output, b"42\n");
    print!("{}", String::from_utf8_lossy(&output));
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn captures_script_output() {
        super::main().unwrap();
    }
}
