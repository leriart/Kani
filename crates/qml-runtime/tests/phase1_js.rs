use std::collections::BTreeMap;

use qml_runtime::{
    FunctionInfo, JsEngine, JsError, JsHost, MiniJs, ObjectId, QmlValue,
};

#[derive(Default)]
struct TestHost {
    now_ms: f64,
    logs: Vec<String>,
    globals: BTreeMap<String, QmlValue>,
}

impl JsHost for TestHost {
    fn read_property(&mut self, _object: ObjectId, _name: &str) -> Option<QmlValue> {
        None
    }

    fn write_property(
        &mut self,
        _object: ObjectId,
        _name: &str,
        _value: QmlValue,
    ) -> Result<(), JsError> {
        Ok(())
    }

    fn lookup_identifier(&mut self, name: &str) -> Option<QmlValue> {
        self.globals.get(name).cloned()
    }

    fn write_identifier(&mut self, name: &str, value: QmlValue) -> Result<(), JsError> {
        self.globals.insert(name.to_string(), value);
        Ok(())
    }

    fn push_scope(&mut self, _object: ObjectId) {}

    fn pop_scope(&mut self) {}

    fn function_info(&mut self, _object: ObjectId, _name: &str) -> Option<FunctionInfo> {
        None
    }

    fn lookup_function(&mut self, _name: &str) -> Option<FunctionInfo> {
        None
    }

    fn call_method(
        &mut self,
        _object: ObjectId,
        _name: &str,
        _args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>> {
        None
    }

    fn now_ms(&mut self) -> f64 {
        self.now_ms
    }

    fn log(&mut self, message: &str) {
        self.logs.push(message.to_string());
    }
}

fn eval(js: &mut MiniJs, source: &str) -> QmlValue {
    let mut host = TestHost::default();
    js.eval(source, &mut host).unwrap()
}

fn number(result: QmlValue) -> f64 {
    result.as_f64().unwrap_or_else(|| panic!("expected number, got {result:?}"))
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn json_parse_handles_standard_json_and_reports_errors() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"JSON.parse('{"a":1,"b":[true,false,null,"line\\n\\u00e9\\ud83d\\ude00"],"n":-12.5e2}')"#,
    );
    let QmlValue::Map(map) = value else {
        panic!("expected map");
    };
    assert_eq!(map.get("a"), Some(&QmlValue::Number(1.0)));
    assert_eq!(map.get("n"), Some(&QmlValue::Number(-1250.0)));
    match map.get("b") {
        Some(QmlValue::Array(values)) => {
            assert_eq!(values[0], QmlValue::Bool(true));
            assert_eq!(values[1], QmlValue::Bool(false));
            assert_eq!(values[2], QmlValue::Null);
            assert_eq!(
                values[3],
                QmlValue::String("line\n\u{00e9}\u{1f600}".to_string())
            );
        }
        other => panic!("expected array, got {other:?}"),
    }

    assert_eq!(eval(&mut js, "JSON.parse('0')"), QmlValue::Number(0.0));
    assert_eq!(
        eval(&mut js, r#"JSON.parse('"\\/"')"#),
        QmlValue::String("/".to_string())
    );

    let mut host = TestHost::default();
    let err = js.eval(r#"JSON.parse('{"a":}')"#, &mut host).unwrap_err();
    assert!(err.message.contains("JSON.parse"), "{err:?}");
    assert!(js.eval("JSON.parse('[1,]')", &mut host).is_err());
    assert!(js.eval("JSON.parse('01')", &mut host).is_err());
    assert!(js.eval("JSON.parse('true extra')", &mut host).is_err());
}

#[test]
fn color_string_channels_expose_rgba() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r##"
        var hex = "#ff8000";
        var argb = "#80ff0000";
        var short = "#f80";
        var shortArgb = "#8f00";
        var rgb = "rgb(255, 128, 0)";
        var rgba = "rgba(0, 0, 255, 0.5)";
        var named = "red";
        var clear = "transparent";
        var plain = "not-a-color";
        [
            hex.r, hex.g, hex.b, hex.a,
            argb.r, argb.a,
            short.r, short.g, short.b,
            shortArgb.a, shortArgb.r,
            rgb.r, rgb.g,
            rgba.b, rgba.a,
            named.r, named.g,
            clear.a,
            typeof plain.r
        ];
        "##,
    );
    let QmlValue::Array(v) = value else {
        panic!("expected array");
    };
    assert_close(number(v[0].clone()), 1.0);
    assert_close(number(v[1].clone()), 128.0 / 255.0);
    assert_close(number(v[2].clone()), 0.0);
    assert_close(number(v[3].clone()), 1.0);
    assert_close(number(v[4].clone()), 1.0);
    assert_close(number(v[5].clone()), 128.0 / 255.0);
    assert_close(number(v[6].clone()), 1.0);
    assert_close(number(v[7].clone()), 0x88 as f64 / 255.0);
    assert_close(number(v[8].clone()), 0.0);
    assert_close(number(v[9].clone()), 0x88 as f64 / 255.0);
    assert_close(number(v[10].clone()), 1.0);
    assert_close(number(v[11].clone()), 1.0);
    assert_close(number(v[12].clone()), 128.0 / 255.0);
    assert_close(number(v[13].clone()), 1.0);
    assert_close(number(v[14].clone()), 0.5);
    assert_close(number(v[15].clone()), 1.0);
    assert_close(number(v[16].clone()), 0.0);
    assert_close(number(v[17].clone()), 0.0);
    assert_eq!(v[18], QmlValue::String("undefined".to_string()));
}

#[test]
fn delete_removes_map_keys_and_returns_boolean() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var m = { a: 1, b: 2 };
        var r1 = delete m.a;
        var r2 = delete m.missing;
        var r3 = delete m["b"];
        var keys = Object.keys(m).join(",");
        var x = 1;
        var r4 = delete x;
        [r1, r2, r3, keys, m.a === undefined, r4];
        "#,
    );
    assert_eq!(
        value,
        QmlValue::Array(vec![
            QmlValue::Bool(true),
            QmlValue::Bool(true),
            QmlValue::Bool(true),
            QmlValue::String(String::new()),
            QmlValue::Bool(true),
            QmlValue::Bool(false),
        ])
    );
}

#[test]
fn string_replace_accepts_function_replacers() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var first = "a-b-a".replace("a", function(m, offset, original) {
            return m.toUpperCase() + offset + ":" + original.length;
        });
        var all = "a-b-a".replaceAll("a", (m, offset) => m.toUpperCase() + offset);
        var regex = "2024-05-06".replace(/(\d+)-(\d+)-(\d+)/, function(m, y, mo, d, offset, orig) {
            return d + "/" + mo + "/" + y + "@" + offset + "/" + orig.length;
        });
        var global = "a1b2".replace(/\d/g, function(m, offset, orig) {
            return "[" + m + ":" + offset + ":" + orig.length + "]";
        });
        var up = function(m) { return m.toUpperCase(); };
        var closure = "abc".replace(/b/, up);
        var optional = "b".replace(/(a)?(b)/, function(m, a, b, offset) {
            return (a === undefined ? "X" : a) + b + offset;
        });
        [first, all, regex, global, closure, optional];
        "#,
    );
    let QmlValue::Array(v) = value else {
        panic!("expected array");
    };
    assert_eq!(v[0], QmlValue::String("A0:5-b-a".to_string()));
    assert_eq!(v[1], QmlValue::String("A0-b-A4".to_string()));
    assert_eq!(v[2], QmlValue::String("06/05/2024@0/10".to_string()));
    assert_eq!(v[3], QmlValue::String("a[1:1:4]b[2:3:4]".to_string()));
    assert_eq!(v[4], QmlValue::String("aBc".to_string()));
    assert_eq!(v[5], QmlValue::String("Xb0".to_string()));
}

#[test]
fn first_class_functions_and_closures_work() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var pickHt = function(key) { return key === "a" ? 10 : 20; };
        const stamp = (m, s2, f) => m + ":" + s2 + ":" + f;
        var obj = { fn: function(x) { return x * 2; }, base: 5 };
        obj.add = function(x) { return x + 1; };

        function named(x) { return x + 1; }
        function makeCounter(start) {
            var n = start;
            return function(step) { n += step; return n; };
        }
        function nested(base) {
            return function(x) {
                return function(y) { return base + x + y; };
            };
        }
        var counter = makeCounter(10);
        var c1 = counter(1);
        var c2 = counter(2);
        var nestedFn = nested(1)(2);
        var returned = (function() { return function() { return 7; }; })();

        var fnVar = (x) => x * 3;
        function double(x) { return x * 2; }
        function compare(a, b) { return a - b; }
        var arr = [3, 1, 2];
        arr.sort(compare);
        var mapped = arr.map(double);
        var mappedVar = arr.map(fnVar);
        var filtered = [1, 2, 3, 4].filter(function(x) { return x % 2 === 0; });
        var multiplied = [2, 3].map((x) => x * 10);
        [
            pickHt("a"), pickHt("b"),
            stamp("m", "s", "f"),
            obj.fn(4), obj.add(8),
            named(2),
            c1, c2,
            nestedFn(3),
            returned(),
            typeof fnVar, typeof named, typeof pickHt,
            mapped[0], mapped[1], mapped[2],
            mappedVar[0], filtered.join(","), multiplied.join(",")
        ];
        "#,
    );
    let QmlValue::Array(v) = value else {
        panic!("expected array");
    };
    assert_eq!(v[0], QmlValue::Number(10.0));
    assert_eq!(v[1], QmlValue::Number(20.0));
    assert_eq!(v[2], QmlValue::String("m:s:f".to_string()));
    assert_eq!(v[3], QmlValue::Number(8.0));
    assert_eq!(v[4], QmlValue::Number(9.0));
    assert_eq!(v[5], QmlValue::Number(3.0));
    assert_eq!(v[6], QmlValue::Number(11.0));
    assert_eq!(v[7], QmlValue::Number(13.0));
    assert_eq!(v[8], QmlValue::Number(6.0));
    assert_eq!(v[9], QmlValue::Number(7.0));
    assert_eq!(v[10], QmlValue::String("function".to_string()));
    assert_eq!(v[11], QmlValue::String("function".to_string()));
    assert_eq!(v[12], QmlValue::String("function".to_string()));
    assert_eq!(v[13], QmlValue::Number(2.0));
    assert_eq!(v[14], QmlValue::Number(4.0));
    assert_eq!(v[15], QmlValue::Number(6.0));
    assert_eq!(v[16], QmlValue::Number(3.0));
    assert_eq!(v[17], QmlValue::String("2,4".to_string()));
    assert_eq!(v[18], QmlValue::String("20,30".to_string()));

    // A function value returned from one evaluation can be stored through the
    // host and invoked later while sharing the closure table.
    let mut host = TestHost::default();
    let function = js
        .eval(
            "var base = 4; (function(x) { return base + x; })",
            &mut host,
        )
        .unwrap();
    assert!(matches!(function, QmlValue::Function(_)));
    host.globals.insert("fn".to_string(), function);
    let result = js.eval("fn(6)", &mut host).unwrap();
    assert_eq!(result, QmlValue::Number(10.0));
}

#[test]
fn math_intrinsics_cover_kabuto_helpers() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        [
            Math.imul(2, 3),
            Math.imul(0xffffffff, 5),
            Math.hypot(3, 4),
            Math.hypot(),
            Math.tanh(0),
            Math.tanh(1),
            Math.clz32(1),
            Math.fround(1.1)
        ];
        "#,
    );
    let QmlValue::Array(v) = value else {
        panic!("expected array");
    };
    assert_eq!(v[0], QmlValue::Number(6.0));
    assert_eq!(v[1], QmlValue::Number(-5.0));
    assert_eq!(v[2], QmlValue::Number(5.0));
    assert_eq!(v[3], QmlValue::Number(0.0));
    assert_eq!(v[4], QmlValue::Number(0.0));
    assert_close(number(v[5].clone()), 1.0f64.tanh());
    assert_eq!(v[6], QmlValue::Number(31.0));
    assert_close(number(v[7].clone()), 1.1f32 as f64);
}

#[test]
fn date_utc_comparisons_and_setters() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var epoch = Date.UTC(1970, 0, 1);
        var utc = Date.UTC(2024, 0, 2);
        var d = new Date(utc);
        var initial = [d.getFullYear(), d.getMonth(), d.getDate()];
        d.setDate(20);
        var afterDate = d.getDate();
        d.setHours(0, 0, 0, 0);
        var afterHours = [d.getHours(), d.getMinutes(), d.getSeconds(), d.getMilliseconds()];
        d.setMinutes(5);
        d.setSeconds(6);
        d.setMilliseconds(7);
        var afterTime = [d.getMinutes(), d.getSeconds(), d.getMilliseconds()];
        var a = new Date(1000);
        var b = new Date(2000);
        var cmp = [a < b, a <= b, b > a, b >= a, a == new Date(1000), a == b, a != b, a == 1000, a < 500];
        [epoch, initial[0], initial[1], initial[2], afterDate, afterHours[0], afterHours[1], afterTime[0], afterTime[1], afterTime[2], cmp[0], cmp[1], cmp[2], cmp[3], cmp[4], cmp[5], cmp[6], cmp[7], cmp[8]];
        "#,
    );
    let QmlValue::Array(v) = value else {
        panic!("expected array");
    };
    assert_eq!(v[0], QmlValue::Number(0.0));
    assert_eq!(v[1], QmlValue::Number(2024.0));
    assert_eq!(v[2], QmlValue::Number(0.0));
    assert_eq!(v[3], QmlValue::Number(2.0));
    assert_eq!(v[4], QmlValue::Number(20.0));
    assert_eq!(v[5], QmlValue::Number(0.0));
    assert_eq!(v[6], QmlValue::Number(0.0));
    assert_eq!(v[7], QmlValue::Number(5.0));
    assert_eq!(v[8], QmlValue::Number(6.0));
    assert_eq!(v[9], QmlValue::Number(7.0));
    for index in 10..15 {
        assert_eq!(v[index], QmlValue::Bool(true), "index {index}");
    }
    assert_eq!(v[15], QmlValue::Bool(false));
    assert_eq!(v[16], QmlValue::Bool(true));
    assert_eq!(v[17], QmlValue::Bool(true));
    assert_eq!(v[18], QmlValue::Bool(false));
}

#[test]
fn bitwise_xor_assignment_is_supported() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var x = 5;
        x ^= 3;
        var y = 0xff;
        y ^= 0x0f;
        var z = 0xf0;
        z &= 0x3c;
        var w = 1;
        w |= 4;
        [x, y, z, w];
        "#,
    );
    assert_eq!(
        value,
        QmlValue::Array(vec![
            QmlValue::Number(6.0),
            QmlValue::Number(240.0),
            QmlValue::Number(48.0),
            QmlValue::Number(5.0),
        ])
    );
}

#[test]
fn optional_chaining_short_circuits_nullish_values() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var missing = null;
        var obj = { a: { b: 2 }, fn: function(x) { return x + 1; }, arr: [1, 2] };
        var a = missing?.foo;
        var b = missing?.foo.bar;
        var c = missing?.fn?.(1);
        var d = obj?.a?.b;
        var e = obj?.missing?.x;
        var f = obj?.fn?.(4);
        var g = obj?.fn(5);
        var h = obj?.arr?.length;
        var i = obj?.arr?.[1];
        [typeof a, typeof b, typeof c, d, typeof e, f, g, h, i, missing?.[0]];
        "#,
    );
    let QmlValue::Array(v) = value else {
        panic!("expected array");
    };
    assert_eq!(v[0], QmlValue::String("undefined".to_string()));
    assert_eq!(v[1], QmlValue::String("undefined".to_string()));
    assert_eq!(v[2], QmlValue::String("undefined".to_string()));
    assert_eq!(v[3], QmlValue::Number(2.0));
    assert_eq!(v[4], QmlValue::String("undefined".to_string()));
    assert_eq!(v[5], QmlValue::Number(5.0));
    assert_eq!(v[6], QmlValue::Number(6.0));
    assert_eq!(v[7], QmlValue::Number(2.0));
    assert_eq!(v[8], QmlValue::Number(2.0));
    assert_eq!(v[9], QmlValue::Undefined);
}

#[test]
fn qt_call_later_queues_and_drains_callbacks_fifo() {
    let mut js = MiniJs::new();
    let mut host = TestHost::default();
    js.eval(
        r#"
        console.log("sync");
        Qt.callLater(function() { console.log("first"); });
        Qt.callLater(function(value) { console.log("second:" + value); }, 42);
        var n = 0;
        Qt.callLater(function() { n += 1; console.log("n=" + n); });
        Qt.callLater(function() { n += 1; console.log("n=" + n); });
        "#,
        &mut host,
    )
    .unwrap();
    assert_eq!(host.logs, vec!["sync".to_string()]);
    js.drain_deferred(&mut host).unwrap();
    assert_eq!(
        host.logs,
        vec![
            "sync".to_string(),
            "first".to_string(),
            "second:42".to_string(),
            "n=1".to_string(),
            "n=2".to_string(),
        ]
    );
    js.drain_deferred(&mut host).unwrap();
    assert_eq!(host.logs.len(), 5);

    // A local `Qt` binding shadows the namespace hook.
    let mut js2 = MiniJs::new();
    let mut host2 = TestHost::default();
    js2.eval(
        r#"
        var Qt = { callLater: function(fn) { console.log("local"); } };
        Qt.callLater(function() { console.log("queued"); });
        "#,
        &mut host2,
    )
    .unwrap();
    assert_eq!(host2.logs, vec!["local".to_string()]);
    js2.drain_deferred(&mut host2).unwrap();
    assert_eq!(host2.logs, vec!["local".to_string()]);
}
