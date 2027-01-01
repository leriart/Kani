use std::collections::BTreeMap;

use qml_runtime::{FunctionInfo, JsEngine, JsError, JsHost, MiniJs, ObjectId, QmlValue};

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
    fn write_property(&mut self, _object: ObjectId, _name: &str, _value: QmlValue) -> Result<(), JsError> {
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
    fn call_method(&mut self, _object: ObjectId, _name: &str, _args: &[QmlValue]) -> Option<Result<QmlValue, JsError>> {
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
    js.eval(source, &mut host)
        .unwrap_or_else(|error| panic!("eval failed for `{source}`: {error}"))
}

fn strings(value: QmlValue) -> Vec<String> {
    match value {
        QmlValue::Array(values) => values.into_iter().map(|v| v.to_js_string()).collect(),
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn regex_backreferences_named_groups_and_lookaround_work() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var dup = /(\w+)\s+\1/.exec("hello hello")[0];
        var named = /(?<word>\w+)-\k<word>/.exec("abc-abc");
        var namedGroup = named.groups.word;
        var namedReplaced = "2024-05".replace(/(?<year>\d{4})-(?<month>\d{2})/, "$<month>/$<year>");
        var lookahead = /foo(?=bar)/.exec("foobar")[0];
        var negAhead = /foo(?!bar)/.test("foobaz");
        var lookbehind = /(?<=\$)\d+/.exec("cost $42")[0];
        var negBehind = /(?<!-)\d+/.exec("ab 12 -34")[0];
        var altBacktrack = /(a|ab)c/.exec("abc")[0];
        [
            dup, named[0], named[1], namedGroup, namedReplaced, lookahead, negAhead,
            lookbehind, negBehind, altBacktrack
        ];
        "#,
    );
    assert_eq!(
        strings(value),
        vec![
            "hello hello",
            "abc-abc",
            "abc",
            "abc",
            "05/2024",
            "foo",
            "true",
            "42",
            "12",
            "abc"
        ]
    );
}

#[test]
fn map_set_identity_order_iterators_and_freeze_semantics() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var s = new Set();
        s.add(NaN); s.add(NaN); s.add(-0); s.add(0); s.add("a"); s.add("a");
        var setSize = s.size;
        s.delete("a"); s.add("a");
        var setOrder = Array.from(s).map(x => String(x)).join("|");

        var k1 = { id: 1 };
        var k2 = { id: 1 };
        var m = new Map();
        m.set(k1, "one"); m.set(k2, "two"); m.set("x", 1);
        var objIdentity = [m.size, m.get(k1), m.get(k2), m.get({ id: 1 }) === undefined];
        var it = m.values();
        var first = it.next();
        var second = it.next();
        var mapOrder = [];
        for (const [k, v] of m) mapOrder.push(typeof k === "object" ? v : k + "=" + v);

        var frozen = Object.freeze({ a: 1 });
        frozen.a = 2; frozen.b = 3; delete frozen.a;
        var sealed = Object.seal({ a: 1 });
        sealed.a = 5; sealed.b = 2; delete sealed.a;
        var prevented = Object.preventExtensions({ a: 1 });
        prevented.a = 4; prevented.b = 2;
        [
            setSize, setOrder,
            objIdentity[0], objIdentity[1], objIdentity[2], objIdentity[3],
            first.done, first.value, second.done, typeof second.value,
            mapOrder.join(","),
            frozen.a, "b" in frozen, Object.isFrozen(frozen),
            sealed.a, "b" in sealed, Object.isSealed(sealed), Object.isFrozen(sealed),
            prevented.a, "b" in prevented, Object.isExtensible(prevented),
            Object.isExtensible({})
        ];
        "#,
    );
    match value {
        QmlValue::Array(v) => {
            assert_eq!(v[0], QmlValue::Number(3.0));
            assert_eq!(v[1], QmlValue::String("NaN|0|a".to_string()));
            assert_eq!(v[2], QmlValue::Number(3.0));
            assert_eq!(v[3], QmlValue::String("one".to_string()));
            assert_eq!(v[4], QmlValue::String("two".to_string()));
            assert_eq!(v[5], QmlValue::Bool(true));
            assert_eq!(v[6], QmlValue::Bool(false));
            assert_eq!(v[7], QmlValue::String("one".to_string()));
            assert_eq!(v[8], QmlValue::Bool(false));
            assert_eq!(v[9], QmlValue::String("string".to_string()));
            assert_eq!(v[10], QmlValue::String("one,two,x=1".to_string()));
            assert_eq!(v[11], QmlValue::Number(1.0));
            assert_eq!(v[12], QmlValue::Bool(false));
            assert_eq!(v[13], QmlValue::Bool(true));
            assert_eq!(v[14], QmlValue::Number(5.0));
            assert_eq!(v[15], QmlValue::Bool(false));
            assert_eq!(v[16], QmlValue::Bool(true));
            assert_eq!(v[17], QmlValue::Bool(false));
            assert_eq!(v[18], QmlValue::Number(4.0));
            assert_eq!(v[19], QmlValue::Bool(false));
            assert_eq!(v[20], QmlValue::Bool(false));
            assert_eq!(v[21], QmlValue::Bool(true));
        }
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn tagged_templates_and_generators_work() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        function tag(strings, ...values) {
            return strings[0] + "|" + values.join(",") + "|" + strings[1] + "|" + strings.raw[0];
        }
        var tagged = tag`line\n${2 + 3}end`;
        var raw = String.raw`a\nb${4}`;
        var joined = tag`x${1}y`.length > 0;
        function* range(start, end) {
            for (let i = start; i < end; i++) yield i;
        }
        var log = [];
        function* inner() { yield "a"; yield "b"; }
        function* outer() { yield 0; yield* inner(); yield 3; }
        var g = range(1, 4);
        var g1 = g.next();
        var g2 = g.next();
        var rest = [];
        for (const n of g) rest.push(n);
        var og = outer();
        var collected = [...og];
        var lazy = [];
        function* sideEffect() { lazy.push("start"); yield 1; }
        var it = sideEffect();
        var before = lazy.length;
        var first = it.next();
        var after = lazy.length;
        [
            tagged, raw, joined,
            g1.value, g1.done, g2.value,
            rest.join(","),
            collected.join(","),
            before, first.value, after
        ];
        "#,
    );
    assert_eq!(
        strings(value),
        vec![
            "line\n|5|end|line\\n",
            "a\\nb4",
            "true",
            "1",
            "false",
            "2",
            "3",
            "0,a,b,3",
            "0",
            "1",
            "1"
        ]
    );
}

#[test]
fn async_await_and_promises_work() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        async function answer() {
            var v = await Promise.resolve(40);
            return v + 2;
        }
        var p = answer();
        var chain = p.then(x => x * 2).then(x => x + 1);
        var caught = Promise.reject("bad").catch(e => "caught:" + e);
        var all = Promise.all([Promise.resolve(1), 2, Promise.resolve(3)]);
        var constructed = await new Promise((resolve) => resolve(7));
        var failed = false;
        try { await Promise.reject("oops"); } catch (e) { failed = e === "oops"; }
        var awaited = await p;
        var chained = await chain;
        var caughtValue = await caught;
        var allValue = await all;
        [
            p instanceof Object,
            awaited, chained, caughtValue, allValue.then ? "promise" : allValue.join("+"),
            constructed, failed
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Bool(true));
    assert_eq!(v[1], QmlValue::Number(42.0));
    assert_eq!(v[2], QmlValue::Number(85.0));
    assert_eq!(v[3], QmlValue::String("caught:bad".to_string()));
    assert_eq!(v[4], QmlValue::String("1+2+3".to_string()));
    assert_eq!(v[5], QmlValue::Number(7.0));
    assert_eq!(v[6], QmlValue::Bool(true));
    let mut js = MiniJs::new();
    let all_value = eval(
        &mut js,
        r#"var all = Promise.all([Promise.resolve(1), 2, Promise.resolve(3)]); await all;"#,
    );
    match all_value {
        QmlValue::Array(values) => {
            assert_eq!(values, vec![QmlValue::Number(1.0), QmlValue::Number(2.0), QmlValue::Number(3.0)]);
        }
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn date_offset_parsing_and_utc_basics() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var d = new Date("2024-01-02T03:04:05+02:00");
        var parsed = Date.parse("2024-01-02T03:04:05-05:00");
        var z = new Date(0);
        [
            d.toISOString(),
            parsed === Date.UTC(2024, 0, 2, 8, 4, 5),
            z.getUTCHours(),
            z.getTimezoneOffset()
        ];
        "#,
    );
    assert_eq!(
        strings(value),
        vec![
            "2024-01-02T01:04:05.000Z",
            "true",
            "0",
            "0"
        ]
    );
}


