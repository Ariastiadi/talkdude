//! "Run" for JavaScript code in answers. The Edge version runs it here with the
//! Boa engine (pure Rust); the app runs it in a Web Worker on the screen instead.
//! The code has no access to files, the network or the app: only plain
//! JavaScript and console.log. Loops and recursion are limited.

/// What the code printed, and its error if it failed.
pub struct RunResult {
    pub output: String,
    pub error: Option<String>,
}

#[cfg(any(target_arch = "wasm32", test))]
pub use engine::*;

#[cfg(any(target_arch = "wasm32", test))]
mod engine {
    use super::RunResult;
    use std::cell::RefCell;

    use boa_engine::object::ObjectInitializer;
    use boa_engine::property::Attribute;
    use boa_engine::context::ContextBuilder;
    use boa_engine::{js_string, Context, JsResult, JsValue, NativeFunction, Source};

    thread_local! {
        static OUT: RefCell<String> = const { RefCell::new(String::new()) };
    }

    const MAX_OUTPUT: usize = 20_000;

    fn show(v: &JsValue, ctx: &mut Context) -> String {
        if let Some(s) = v.as_string() {
            return s.to_std_string_escaped();
        }
        // Objects and arrays as JSON when possible.
        if v.is_object() {
            if let Ok(j) = v.to_json(ctx) {
                if let Some(j) = j {
                    return j.to_string();
                }
            }
        }
        v.to_string(ctx).map(|s| s.to_std_string_escaped()).unwrap_or_else(|_| "?".into())
    }

    fn log(_this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
        let line = args.iter().map(|a| show(a, ctx)).collect::<Vec<_>>().join(" ");
        OUT.with(|o| {
            let mut o = o.borrow_mut();
            if o.len() < MAX_OUTPUT {
                o.push_str(&line);
                o.push('\n');
            }
        });
        Ok(JsValue::undefined())
    }


    /// How many engine steps one Run may take (a few seconds of work). Counted across
    /// all function calls, so nested endless loops stop too.
    pub const STEP_BUDGET: usize = 1_000_000_000;

    /// Runs JavaScript and returns what it printed (and the last value).
    pub fn run_js(code: &str) -> RunResult {
        run_js_with(code, STEP_BUDGET)
    }

    pub fn run_js_with(code: &str, budget: usize) -> RunResult {
        OUT.with(|o| o.borrow_mut().clear());
        let Ok(mut ctx) = ContextBuilder::new().instructions_remaining(budget).build() else {
            return RunResult { output: String::new(), error: Some("JavaScript could not start.".into()) };
        };
        ctx.runtime_limits_mut().set_loop_iteration_limit(20_000_000);
        ctx.runtime_limits_mut().set_recursion_limit(2_000);
        ctx.runtime_limits_mut().set_stack_size_limit(10_000);
        let console = ObjectInitializer::new(&mut ctx)
            .function(NativeFunction::from_fn_ptr(log), js_string!("log"), 0)
            .function(NativeFunction::from_fn_ptr(log), js_string!("info"), 0)
            .function(NativeFunction::from_fn_ptr(log), js_string!("warn"), 0)
            .function(NativeFunction::from_fn_ptr(log), js_string!("error"), 0)
            .function(NativeFunction::from_fn_ptr(log), js_string!("debug"), 0)
            .build();
        let _ = ctx.register_global_property(js_string!("console"), console, Attribute::all());
        let _ = ctx.register_global_callable(js_string!("print"), 0, NativeFunction::from_fn_ptr(log));
        let result = ctx.eval(Source::from_bytes(code));
        let _ = ctx.run_jobs();
        let mut output = OUT.with(|o| o.borrow().clone());
        match result {
            Ok(v) => {
                if !v.is_undefined() && output.trim().is_empty() {
                    output = show(&v, &mut ctx);
                }
                RunResult { output: output.trim_end().to_string(), error: None }
            }
            Err(e) => {
                let msg = e
                    .try_native(&mut ctx)
                    .map(|n| n.to_string())
                    .unwrap_or_else(|_| e.to_string());
                let msg = if msg.contains("NoInstructionsRemain") || msg.contains("instruction budget") {
                    "The code ran too long and was stopped.".to_string()
                } else {
                    msg
                };
                RunResult { output: output.trim_end().to_string(), error: Some(msg) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_and_returns() {
        let r = run_js("console.log('hi', 1+2, [1,2], {a:1}); const f = n => n < 2 ? n : f(n-1) + f(n-2); console.log(f(15));");
        assert_eq!(r.output, "hi 3 [1,2] {\"a\":1}\n610");
        assert!(r.error.is_none());
        assert_eq!(run_js("6*7").output, "42");
    }

    #[test]
    fn errors_and_limits() {
        let r = run_js("console.log('before'); undefinedThing();");
        assert_eq!(r.output, "before");
        assert!(r.error.unwrap().contains("undefinedThing"));
        let r = run_js("while(true){}");
        assert!(r.error.is_some(), "endless loop must stop");
        let r = run_js("function f(){ return f(); } f();");
        assert!(r.error.is_some(), "endless recursion must stop");
        assert!(run_js("typeof fetch + typeof require + typeof process").output == "undefinedundefinedundefined");
        // Nested loops reset Boa's loop limit; the step budget still stops them.
        let r = run_js_with("function f(){for(let i=0;i<1e7;i++);} for(let j=0;j<1e7;j++) f();", 5_000_000);
        assert_eq!(r.error.as_deref(), Some("The code ran too long and was stopped."));
    }

    #[test]
    #[ignore]
    fn step_speed() {
        let t = std::time::Instant::now();
        let r = run_js_with("function f(){for(let i=0;i<1e6;i++);} for(;;) f();", 100_000_000);
        eprintln!("100M steps: {:?} {:?}", t.elapsed(), r.error);
    }
}
