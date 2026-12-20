use macro_wasmer_universal_test::universal_test;
#[cfg(feature = "js")]
use wasm_bindgen_test::*;

use anyhow::Result;
use wasmer::*;

#[universal_test]
#[cfg_attr(
    all(target_os = "windows", feature = "v8"),
    ignore = "flaky test on windows when using v8"
)]
fn pass_i64_between_host_and_plugin() -> Result<(), String> {
    let mut store = Store::default();

    let wat = r#"(module
        (func $add_one_i64 (import "host" "add_one_i64") (param i64) (result i64))
        (func (export "add_three_i64") (param i64) (result i64)
            (i64.add (call $add_one_i64 (i64.add (local.get 0) (i64.const 1))) (i64.const 1))
        )
    )"#;
    let module = Module::new(&store, wat).map_err(|e| format!("{e:?}"))?;

    let imports = {
        imports! {
            "host" => {
                "add_one_i64" => Function::new_typed(&mut store, |value: i64| value.wrapping_add(1)),
            },
        }
    };

    let instance = Instance::new(&mut store, &module, &imports).map_err(|e| format!("{e:?}"))?;
    let add_three_i64 = instance
        .exports
        .get_typed_function::<i64, i64>(&store, "add_three_i64")
        .map_err(|e| format!("{e:?}"))?;

    let mut numbers = Vec::<i64>::new();
    numbers.extend(-4..=4);
    numbers.extend((i64::MAX - 4)..=i64::MAX);
    numbers.extend((i64::MIN)..=(i64::MIN + 4));

    for number in numbers {
        let wasm_result = add_three_i64
            .call(&mut store, number)
            .map_err(|e| format!("{e:?}"))?;
        let compare_result = number.wrapping_add(3);

        assert_eq!(wasm_result, compare_result)
    }
    Ok(())
}

#[universal_test]
#[cfg_attr(
    all(target_os = "windows", feature = "v8"),
    ignore = "flaky test on windows when using v8"
)]
fn pass_u64_between_host_and_plugin() -> Result<(), String> {
    let mut store = Store::default();

    let wat = r#"(module
        (func $add_one_u64 (import "host" "add_one_u64") (param i64) (result i64))
        (func (export "add_three_u64") (param i64) (result i64)
            (i64.add (call $add_one_u64 (i64.add (local.get 0) (i64.const 1))) (i64.const 1))
        )
    )"#;
    let module = Module::new(&store, wat).map_err(|e| format!("{e:?}"))?;

    let imports = {
        imports! {
            "host" => {
                "add_one_u64" => Function::new_typed(&mut store, |value: u64| value.wrapping_add(1)),
            },
        }
    };

    let instance = Instance::new(&mut store, &module, &imports).map_err(|e| format!("{e:?}"))?;
    let add_three_u64 = instance
        .exports
        .get_typed_function::<u64, u64>(&store, "add_three_u64")
        .map_err(|e| format!("{e:?}"))?;

    let mut numbers = Vec::<u64>::new();
    numbers.extend(0..=4);
    numbers.extend((u64::MAX / 2 - 4)..=(u64::MAX / 2 + 4));
    numbers.extend((u64::MAX - 4)..=u64::MAX);

    for number in numbers {
        let wasm_result = add_three_u64
            .call(&mut store, number)
            .map_err(|e| format!("{e:?}"))?;
        let compare_result = number.wrapping_add(3);

        assert_eq!(wasm_result, compare_result)
    }
    Ok(())
}

#[universal_test]
fn calling_function_exports() -> Result<()> {
    let mut store = Store::default();
    let wat = r#"(module
    (func (export "add") (param $lhs i32) (param $rhs i32) (result i32)
        local.get $lhs
        local.get $rhs
        i32.add)
)"#;
    let module = Module::new(&store, wat)?;
    let imports = imports! {
        // "host" => {
        //     "host_func1" => Function::new_typed(&mut store, |p: u64| {
        //         println!("host_func1: Found number {}", p);
        //         // assert_eq!(p, u64::max_value());
        //     }),
        // }
    };
    let instance = Instance::new(&mut store, &module, &imports)?;

    let add: TypedFunction<(i32, i32), i32> = instance.exports.get_typed_function(&store, "add")?;

    let result = add.call(&mut store, 10, 20)?;
    assert_eq!(result, 30);

    Ok(())
}

#[universal_test]
fn back_and_forth_with_imports() -> Result<()> {
    let mut store = Store::default();
    // We can use the WAT syntax as well!
    let module = Module::new(
        &store,
        br#"(module
            (func $sum (import "env" "sum") (param i32 i32) (result i32))
            (func (export "add_one") (param i32) (result i32)
                (call $sum (local.get 0) (i32.const 1))
            )
        )"#,
    )?;

    fn sum(a: i32, b: i32) -> i32 {
        println!("Summing: {a}+{b}");
        a + b
    }

    let import_object = imports! {
        "env" => {
            "sum" => Function::new_typed(&mut store, sum),
        }
    };
    let instance = Instance::new(&mut store, &module, &import_object)?;

    let add_one: TypedFunction<i32, i32> =
        instance.exports.get_typed_function(&store, "add_one")?;
    add_one.call(&mut store, 1)?;

    Ok(())
}

/// A host function that returns an error must give the caller a trap that
/// carries that error. On the wasmi backend the error was passed to
/// `wasm_trap_new` with no trailing NUL byte, which panics inside an
/// `extern "C"` function and aborts the process.
#[universal_test]
fn host_function_error_reaches_the_caller() -> Result<()> {
    #[derive(Debug)]
    struct HostFailure(&'static str);
    impl std::fmt::Display for HostFailure {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "host failure: {}", self.0)
        }
    }
    impl std::error::Error for HostFailure {}

    let mut store = Store::default();
    let module = Module::new(
        &store,
        br#"(module
            (func $fail (import "env" "fail") (result i32))
            (func (export "run") (result i32)
                (call $fail)
            )
        )"#,
    )?;

    fn fail() -> Result<i32, RuntimeError> {
        Err(RuntimeError::user(Box::new(HostFailure("typed"))))
    }

    let fail_dynamic = Function::new(
        &mut store,
        FunctionType::new(vec![], vec![Type::I32]),
        |_args| Err(RuntimeError::user(Box::new(HostFailure("dynamic")))),
    );

    for (name, import) in [
        ("typed", Function::new_typed(&mut store, fail)),
        ("dynamic", fail_dynamic),
    ] {
        let import_object = imports! {
            "env" => {
                "fail" => import,
            }
        };
        let instance = Instance::new(&mut store, &module, &import_object)?;

        let typed: TypedFunction<(), i32> = instance.exports.get_typed_function(&store, "run")?;
        let err = typed.call(&mut store).unwrap_err();
        let failure = err.downcast::<HostFailure>().unwrap_or_else(|e| {
            panic!("{name}: typed call: expected HostFailure, got {e:?}")
        });
        assert_eq!(failure.0, name);

        let run = instance.exports.get_function("run")?;
        let err = run.call(&mut store, &[]).unwrap_err();
        let failure = err.downcast::<HostFailure>().unwrap_or_else(|e| {
            panic!("{name}: dynamic call: expected HostFailure, got {e:?}")
        });
        assert_eq!(failure.0, name);
    }

    Ok(())
}

/// A trap raised by the guest itself must format. Holochain turns every such
/// trap into a string. On the wasmi backend this reads the wasm-c-api trap
/// message, which once went through a pointer to a dead stack slot.
#[universal_test]
fn guest_trap_formats() -> Result<()> {
    let mut store = Store::default();
    let module = Module::new(
        &store,
        br#"(module
            (func (export "run")
                unreachable
            )
        )"#,
    )?;
    let instance = Instance::new(&mut store, &module, &imports! {})?;
    let run: TypedFunction<(), ()> = instance.exports.get_typed_function(&store, "run")?;
    for _ in 0..3 {
        let message = run.call(&mut store).unwrap_err().to_string();
        assert!(
            message.to_lowercase().contains("unreachable"),
            "unexpected trap message: {message}"
        );
    }
    Ok(())
}
