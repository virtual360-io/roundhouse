//! The Ruby half of `support/guarded_calls_app.rs`.

use super::guarded_calls_app::{app, script};

#[test]
fn a_call_respond_to_guards_answers_as_rails() {
    let run = app()
        // Below Ruby's own `Monitor`, not below itself or a model. Spinel compiles no class under `Monitor`.
        .write("app/services/desks.rb", "require \"monitor\"\n\nmodule Desks\n  class Monitor < Monitor\n  end\nend\n")
        .run_ruby(&script());
    run.assert_passes();
    assert!(run.stdout.contains("guarded calls passed"), "{}", run.stdout);
}
