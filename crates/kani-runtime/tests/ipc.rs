// SPDX-License-Identifier: AGPL-3.0-only
use kani_runtime::{
    IpcError, IpcFunctionSpec, IpcParam, IpcRegistry, IpcType, Runtime, RuntimeConfig,
};
use serde_json::json;

const DEMO_QML: &str = r#"
import Quickshell
import Quickshell.Io
QtObject {
    IpcHandler {
        id: ipc
        target: "demo"
        enabled: true
        property int count: 2
        signal changed(int value)
        function increment(step: int): int {
            count = count + step;
            changed(count);
            return count;
        }
        function greet(name: string): string { return "hi " + name; }
        function reset() { count = 0; }
    }
}
"#;

fn runtime() -> Runtime {
    Runtime::with_config(RuntimeConfig::isolated())
}

#[test]
fn ipc_handler_registry_call_prop_signal_and_schema() {
    let mut runtime = runtime();
    runtime.load_str(DEMO_QML).unwrap();
    let stats = runtime.ipc_stats();
    assert_eq!(stats.handlers, 1);
    assert!(stats.functions >= 3, "{stats:?}");
    assert!(stats.properties >= 1);
    assert!(stats.signals >= 1);

    let handlers = runtime.ipc_handlers();
    assert_eq!(handlers.len(), 1);
    let info = &handlers[0];
    assert_eq!(info.target, "demo");
    assert!(info.object.is_some());
    assert!(info.functions.iter().any(|f| f.name == "increment" && f.returns == IpcType::Int));
    assert!(info.functions.iter().any(|f| f.name == "greet" && f.returns == IpcType::String));
    assert!(info.properties.iter().any(|p| p.name == "count"));
    assert!(info.signals.iter().any(|s| s.name == "changed"));

    assert_eq!(runtime.ipc_prop_get("demo", "count").unwrap(), json!(2));
    assert_eq!(
        runtime.ipc_call("demo", "greet", &[json!("bob")]).unwrap(),
        json!("hi bob")
    );
    assert_eq!(
        runtime.ipc_call("demo", "increment", &[json!(3)]).unwrap(),
        json!(5)
    );
    assert_eq!(runtime.ipc_prop_get("demo", "count").unwrap(), json!(5));

    assert_eq!(
        runtime.ipc_call("missing", "x", &[]),
        Err(IpcError::UnknownTarget("missing".into()))
    );
    assert!(matches!(
        runtime.ipc_call("demo", "nope", &[]),
        Err(IpcError::UnknownFunction { .. })
    ));
    assert!(matches!(
        runtime.ipc_prop_get("demo", "nope"),
        Err(IpcError::UnknownProperty { .. })
    ));
    assert!(matches!(
        runtime.ipc_call("demo", "increment", &[json!(1), json!(2)]),
        Err(IpcError::ArgCount { expected: 1, got: 2 })
    ));

    // Typed schema registration overrides the inferred (untyped QML param)
    // signature and enforces argument/return types.
    {
        let handle = runtime.ipc_handle();
        let mut registry = handle.lock().unwrap();
        registry
            .register_function(
                "demo",
                IpcFunctionSpec::new(
                    "increment",
                    vec![IpcParam::new("step", IpcType::Int)],
                    IpcType::Int,
                ),
            )
            .unwrap();
    }
    assert!(matches!(
        runtime.ipc_call("demo", "increment", &[json!("3")]),
        Err(IpcError::ArgType { expected: IpcType::Int, .. })
    ));
    assert_eq!(
        runtime.ipc_call("demo", "increment", &[json!(4)]).unwrap(),
        json!(9)
    );

    // Signal subscriptions: continuous + one-shot (`wait`), disconnected cleanly.
    assert!(runtime.ipc_connect_client(42));
    let stream = runtime.ipc_subscribe(42, "demo", "changed").unwrap();
    let wait = runtime.ipc_subscribe_wait(42, "demo", "changed").unwrap();
    assert_ne!(stream, wait);
    assert_eq!(runtime.ipc_stats().subscriptions, 2);

    assert_eq!(
        runtime.ipc_call("demo", "increment", &[json!(1)]).unwrap(),
        json!(10)
    );
    let events = runtime.ipc_take_events(Some(42));
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(
        events.iter().any(|e| e.subscription_id == stream && e.args == vec![json!(10)]),
        "{events:?}"
    );
    assert!(
        events.iter().any(|e| e.subscription_id == wait && e.args == vec![json!(10)]),
        "{events:?}"
    );
    // The wait subscription was one-shot.
    assert_eq!(runtime.ipc_stats().subscriptions, 1);

    assert_eq!(
        runtime.ipc_call("demo", "increment", &[json!(1)]).unwrap(),
        json!(11)
    );
    let events = runtime.ipc_take_events(Some(42));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].subscription_id, stream);
    assert_eq!(events[0].args, vec![json!(11)]);

    assert!(runtime.ipc_unsubscribe(stream));
    assert!(!runtime.ipc_unsubscribe(stream));
    let removed = runtime.ipc_disconnect_client(42);
    assert_eq!(removed, 0);
    assert_eq!(runtime.ipc_stats().subscriptions, 0);
    assert_eq!(runtime.ipc_stats().clients, 0);

    // Disconnecting a client detaches all subscriptions and queued events.
    let _sub1 = runtime.ipc_subscribe(7, "demo", "changed").unwrap();
    let _sub2 = runtime.ipc_subscribe(7, "demo", "changed").unwrap();
    runtime.ipc_call("demo", "increment", &[json!(1)]).unwrap();
    assert_eq!(runtime.ipc_take_events(None).len(), 2);
    assert_eq!(runtime.ipc_disconnect_client(7), 2);
    assert_eq!(runtime.ipc_stats().subscriptions, 0);
    assert_eq!(runtime.ipc_stats().clients, 0);
    assert_eq!(runtime.ipc_stats().pending_events, 0);

    // Disabled handlers reject calls/subscriptions; re-enabling restores them.
    let object = info.object.unwrap();
    runtime
        .engine_mut()
        .set_property(object, "enabled", false)
        .unwrap();
    runtime.ipc_sync();
    assert_eq!(
        runtime.ipc_call("demo", "reset", &[]),
        Err(IpcError::Disabled("demo".into()))
    );
    assert_eq!(
        runtime.ipc_subscribe(8, "demo", "changed"),
        Err(IpcError::Disabled("demo".into()))
    );
    runtime
        .engine_mut()
        .set_property(object, "enabled", true)
        .unwrap();
    runtime.ipc_sync();
    runtime.ipc_call("demo", "reset", &[]).unwrap();
    assert_eq!(runtime.ipc_prop_get("demo", "count").unwrap(), json!(0));

    // Changing the target renames the handler and detaches old subscriptions.
    let sub = runtime.ipc_subscribe(9, "demo", "changed").unwrap();
    runtime
        .engine_mut()
        .set_property(object, "target", "renamed")
        .unwrap();
    runtime.ipc_sync();
    assert_eq!(
        runtime.ipc_call("demo", "reset", &[]),
        Err(IpcError::UnknownTarget("demo".into()))
    );
    assert!(runtime.ipc_call("renamed", "reset", &[]).is_ok());
    assert_eq!(runtime.ipc_stats().subscriptions, 0, "renamed target detaches old subs");
    assert!(!runtime.ipc_unsubscribe(sub));
}

#[test]
fn ipc_handler_destroy_and_unload_unregister_and_detach() {
    let mut runtime = runtime();
    runtime.load_str(DEMO_QML).unwrap();
    let object = runtime.ipc_handlers()[0].object.unwrap();
    let sub = runtime.ipc_subscribe(3, "demo", "changed").unwrap();
    assert!(sub > 0);
    assert_eq!(runtime.ipc_stats().handlers, 1);
    assert_eq!(runtime.ipc_stats().subscriptions, 1);

    assert!(runtime.engine_mut().destroy_object(object));
    let stats = runtime.ipc_stats();
    assert_eq!(stats.handlers, 0, "{stats:?}");
    assert_eq!(stats.subscriptions, 0, "{stats:?}");
    assert_eq!(
        runtime.ipc_call("demo", "reset", &[]),
        Err(IpcError::UnknownTarget("demo".into()))
    );
    assert!(runtime.ipc_handlers().is_empty());

    runtime.unload_root();
    assert_eq!(runtime.ipc_stats().handlers, 0);
    assert_eq!(runtime.ipc_stats().subscriptions, 0);
    assert_eq!(runtime.ipc_stats().clients, 1);
    runtime.ipc_disconnect_client(3);
    assert_eq!(runtime.ipc_stats().clients, 0);
}

#[test]
fn ipc_reload_detaches_old_generation_and_drops_registry_on_runtime_drop() {
    let mut runtime = runtime();
    runtime.load_str(DEMO_QML).unwrap();
    let generation = runtime.ipc_stats().generation;
    let _sub = runtime.ipc_subscribe(5, "demo", "changed").unwrap();
    let _wait = runtime.ipc_subscribe_wait(5, "demo", "changed").unwrap();
    assert_eq!(runtime.ipc_stats().subscriptions, 2);

    runtime.reload_str(DEMO_QML).unwrap();
    let stats = runtime.ipc_stats();
    assert!(stats.generation > generation);
    assert_eq!(stats.handlers, 1, "{stats:?}");
    assert_eq!(stats.subscriptions, 0, "reload detaches old listeners");
    assert_eq!(
        runtime.ipc_call("demo", "greet", &[json!("x")]).unwrap(),
        json!("hi x")
    );

    let handle = runtime.ipc_handle();
    let _sub = runtime.ipc_subscribe(6, "demo", "changed").unwrap();
    assert_eq!(handle.lock().unwrap().stats().handlers, 1);
    drop(runtime);
    let stats = handle.lock().unwrap().stats();
    assert_eq!(stats.handlers, 0);
    assert_eq!(stats.subscriptions, 0);
    assert_eq!(stats.clients, 0);
    assert_eq!(stats.pending_events, 0);
}

#[test]
fn ipc_registry_stress_cycles_stay_bounded_and_return_to_baseline() {
    let mut runtime = runtime();
    runtime.load_str(DEMO_QML).unwrap();
    let baseline_objects = runtime.engine().object_ids().len();
    let root = runtime.root().unwrap();
    let baseline = runtime.ipc_stats();
    assert_eq!(baseline.handlers, 1);

    // Thousands of client connections/subscriptions cycled to zero.
    for i in 0..3000u64 {
        let client = 10_000 + i;
        assert!(runtime.ipc_connect_client(client));
        let sub = runtime.ipc_subscribe(client, "demo", "changed").unwrap();
        if i % 2 == 0 {
            assert!(runtime.ipc_unsubscribe(sub));
            assert_eq!(runtime.ipc_disconnect_client(client), 0);
        } else {
            assert_eq!(runtime.ipc_disconnect_client(client), 1);
        }
        assert_eq!(runtime.ipc_stats().subscriptions, 0);
        assert_eq!(runtime.ipc_stats().clients, 0);
    }
    let stats = runtime.ipc_stats();
    assert_eq!(stats.handlers, baseline.handlers);
    assert_eq!(stats.subscriptions, 0);
    assert_eq!(stats.clients, 0);
    assert_eq!(stats.pending_events, 0);
    assert_eq!(runtime.engine().object_ids().len(), baseline_objects);

    // Thousands of IpcHandler objects created, registered, and destroyed.
    for i in 0..1500 {
        let object = runtime
            .engine_mut()
            .create_object("IpcHandler", Some(root));
        runtime
            .engine_mut()
            .set_property(object, "target", format!("ep{i}"))
            .unwrap();
        runtime.ipc_sync();
        let stats = runtime.ipc_stats();
        assert!(stats.handlers <= 2, "handlers leaked: {stats:?}");
        if i % 3 == 0 {
            runtime.engine_mut().destroy_object(object);
            runtime.ipc_sync();
        } else {
            assert!(runtime.engine_mut().destroy_object(object));
        }
        assert!(runtime.ipc_stats().handlers <= 1);
    }
    runtime.ipc_sync();
    let stats = runtime.ipc_stats();
    assert_eq!(stats.handlers, baseline.handlers, "{stats:?}");
    assert_eq!(stats.subscriptions, 0);
    assert_eq!(stats.clients, 0);
    assert_eq!(
        runtime.engine().object_ids().len(),
        baseline_objects,
        "objects/scopes leaked across create/destroy"
    );

    // Hundreds of instance reloads with fresh subscriptions.
    for i in 0..400u64 {
        runtime.reload_str(DEMO_QML).unwrap();
        let client = 20_000 + (i % 11);
        let _sub = runtime.ipc_subscribe(client, "demo", "changed").unwrap();
        assert_eq!(runtime.ipc_stats().handlers, 1);
        assert_eq!(runtime.ipc_stats().subscriptions, 1);
    }
    for i in 0..11u64 {
        runtime.ipc_disconnect_client(20_000 + i);
    }
    runtime.reload_str(DEMO_QML).unwrap();
    let stats = runtime.ipc_stats();
    assert_eq!(stats.handlers, 1, "{stats:?}");
    assert_eq!(stats.subscriptions, 0, "{stats:?}");
    assert_eq!(stats.clients, 0, "{stats:?}");
    assert_eq!(stats.pending_events, 0, "{stats:?}");
    assert_eq!(
        runtime.engine().object_ids().len(),
        baseline_objects,
        "objects/scopes leaked across reloads"
    );
    assert_eq!(runtime.ipc_prop_get("demo", "count").unwrap(), json!(2));
}

#[test]
fn ipc_registry_manual_typed_schema_and_event_isolation() {
    let mut registry = IpcRegistry::new();
    registry.register_target("manual", None);
    registry
        .register_function(
            "manual",
            IpcFunctionSpec::new(
                "sum",
                vec![
                    IpcParam::new("a", IpcType::Int),
                    IpcParam::new("b", IpcType::Real),
                ],
                IpcType::Real,
            ),
        )
        .unwrap();
    registry
        .register_property(
            "manual",
            kani_runtime::IpcPropertySpec::new("title", IpcType::String, true),
        )
        .unwrap();
    registry
        .register_signal(
            "manual",
            kani_runtime::IpcSignalSpec::new(
                "changed",
                vec![IpcParam::new("value", IpcType::Int)],
            ),
        )
        .unwrap();
    let info = registry.handlers();
    assert_eq!(info.len(), 1);
    assert_eq!(info[0].functions.len(), 1);
    assert_eq!(info[0].properties.len(), 1);
    assert_eq!(info[0].signals.len(), 1);
    let mut engine = qml_runtime::Engine::new();
    assert!(matches!(
        registry.call(&mut engine, "manual", "sum", &[json!(1), json!(2.5)]),
        Err(IpcError::NoBackingObject(_))
    ));
    assert!(matches!(
        registry.subscribe(1, "manual", "missing"),
        Err(IpcError::UnknownSignal { .. })
    ));
    assert_eq!(registry.stats().subscriptions, 0);
    assert!(registry.connect_client(1));
    assert!(!registry.connect_client(1));
    assert_eq!(registry.disconnect_client(1), 0);
}
