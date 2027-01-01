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
    js.eval(source, &mut host)
        .unwrap_or_else(|error| panic!("eval failed for `{source}`: {error}"))
}

#[test]
fn template_literals_interpolate_and_nest() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        const name = "Kani";
        const count = 3;
        const nested = `outer ${`inner ${count + 1}`}`;
        const obj = { x: 7 };
        const escaped = `line\n${name}\t\${notAnExpr}`;
        [
            `Hello ${name}!`,
            `count=${count} twice=${count * 2}`,
            nested,
            `${obj.x}`,
            escaped,
            `multi
line`
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::String("Hello Kani!".to_string()));
    assert_eq!(v[1], QmlValue::String("count=3 twice=6".to_string()));
    assert_eq!(v[2], QmlValue::String("outer inner 4".to_string()));
    assert_eq!(v[3], QmlValue::String("7".to_string()));
    assert_eq!(v[4], QmlValue::String("line\nKani\t${notAnExpr}".to_string()));
    assert_eq!(v[5], QmlValue::String("multi\nline".to_string()));
}

#[test]
fn destructuring_and_defaults_work() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        const { a, b: renamed, c = 10, nested: { d = 4 }, ...rest } = {
            a: 1, b: 2, nested: {}, extra: 9, more: 8
        };
        const [x, , y = 3, ...tail] = [5, 6, undefined, 7, 8];
        let p = 1, q = 2;
        [p, q] = [q, p];
        let oa = 1, ob = 2;
        ({ a: oa, b: ob } = { a: 10, b: 20 });
        function destructured({ first, second = 2 }, [n1, n2] = [3, 4], suffix = "!") {
            return first + second + n1 + n2 + suffix;
        }
        const arrow = ({ v }, [w = 5]) => v + w;
        [
            a, renamed, c, d, rest.extra, rest.more,
            x, y, tail.length, tail[0], tail[1],
            p, q, oa, ob,
            destructured({ first: 1 }, [2, 2]),
            destructured({ first: 1 }),
            arrow({ v: 3 }, []),
            (() => { const { z } = { z: 9 }; return z; })()
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    let nums: Vec<f64> = v[..15].iter().map(|value| value.as_f64().unwrap()).collect();
    assert_eq!(nums, vec![1.0, 2.0, 10.0, 4.0, 9.0, 8.0, 5.0, 3.0, 2.0, 7.0, 8.0, 2.0, 1.0, 10.0, 20.0]);
    assert_eq!(v[16], QmlValue::String("10!".to_string()));
    assert_eq!(v[17], QmlValue::Number(8.0));
    assert_eq!(v[18], QmlValue::Number(9.0));
    assert_eq!(v[15], QmlValue::String("7!".to_string()));
}

#[test]
fn spread_rest_and_call_arguments_work() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        const a = [1, 2];
        const b = [0, ...a, 3];
        const base = { x: 1, y: 2 };
        const merged = { ...base, y: 5, z: 3 };
        function sum(...nums) { return nums.reduce((acc, n) => acc + n, 0); }
        function first(a, ...rest) { return a + ":" + rest.join("-"); }
        const callSpread = sum(...b, 4);
        const applyVal = Math.max(...[3, 9, 4]);
        const obj = { m(a, b, c) { return `${a}/${b}/${c}`; } };
        [
            b.length, b[0], b[1], b[2], b[3],
            merged.x, merged.y, merged.z,
            sum(1, 2, 3, 4),
            first("a", 1, 2, 3),
            callSpread, applyVal,
            obj.m(...[1, 2], 3)
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Number(4.0));
    assert_eq!(v[1], QmlValue::Number(0.0));
    assert_eq!(v[2], QmlValue::Number(1.0));
    assert_eq!(v[3], QmlValue::Number(2.0));
    assert_eq!(v[4], QmlValue::Number(3.0));
    assert_eq!(v[5], QmlValue::Number(1.0));
    assert_eq!(v[6], QmlValue::Number(5.0));
    assert_eq!(v[7], QmlValue::Number(3.0));
    assert_eq!(v[8], QmlValue::Number(10.0));
    assert_eq!(v[9], QmlValue::String("a:1-2-3".to_string()));
    assert_eq!(v[10], QmlValue::Number(10.0));
    assert_eq!(v[11], QmlValue::Number(9.0));
    assert_eq!(v[12], QmlValue::String("1/2/3".to_string()));
}

#[test]
fn object_literal_accessors_computed_keys_and_methods() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        const key = "dyn";
        const obj = {
            _x: 2,
            get x() { return this._x * 2; },
            set x(v) { this._x = v; },
            [key]: 42,
            ["a" + "b"]: 5,
            inc() { this._x += 1; return this; },
            get [key + "2"]() { return 100; }
        };
        const before = obj.x;
        obj.x = 10;
        const after = obj.x;
        const chained = obj.inc().inc()._x;
        obj.dyn = 99;
        [
            before, after, obj.dyn, obj.ab, obj.dyn2, chained,
            Object.keys(obj).indexOf("x") >= 0,
            typeof obj.x, obj.missing === undefined
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Number(4.0));
    assert_eq!(v[1], QmlValue::Number(20.0));
    assert_eq!(v[2], QmlValue::Number(99.0));
    assert_eq!(v[3], QmlValue::Number(5.0));
    assert_eq!(v[4], QmlValue::Number(100.0));
    assert_eq!(v[5], QmlValue::Number(12.0));
    assert_eq!(v[6], QmlValue::Bool(true));
    assert_eq!(v[7], QmlValue::String("number".to_string()));
    assert_eq!(v[8], QmlValue::Bool(true));
}

#[test]
fn functions_this_call_apply_bind_and_arrow_lexical_this() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        const obj = {
            v: 10,
            getV() { return this.v; },
            makeArrow() { return () => this.v; }
        };
        function add(a, b) { return this.base + a + b; }
        const bound = add.bind({ base: 100 }, 1);
        const callResult = add.call({ base: 2 }, 3, 4);
        const applyResult = add.apply({ base: 5 }, [6, 7]);
        const arrow = obj.makeArrow();
        const detached = obj.getV;
        [
            obj.getV(), arrow(), callResult, applyResult,
            bound(2), add.call({ base: 0 }, 1, 2),
            obj.makeArrow()(), detached.call({ v: 7 })
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Number(10.0));
    assert_eq!(v[1], QmlValue::Number(10.0));
    assert_eq!(v[2], QmlValue::Number(9.0));
    assert_eq!(v[3], QmlValue::Number(18.0));
    assert_eq!(v[4], QmlValue::Number(103.0));
    assert_eq!(v[5], QmlValue::Number(3.0));
    assert_eq!(v[6], QmlValue::Number(10.0));
    assert_eq!(v[7], QmlValue::Number(7.0));
}

#[test]
fn constructors_prototypes_and_kabuto_calculator_parser() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        function Parser(text) {
            this.text = text;
            this.pos = 0;
        }
        Parser.prototype.skipSpaces = function() {
            while (this.pos < this.text.length
                    && /\s/.test(this.text.charAt(this.pos)))
                this.pos += 1;
        };
        Parser.prototype.peek = function() {
            this.skipSpaces();
            return this.text.charAt(this.pos);
        };
        Parser.prototype.parseNumber = function() {
            this.skipSpaces();
            var start = this.pos;
            while (this.pos < this.text.length && /[0-9.]/.test(this.text.charAt(this.pos)))
                this.pos += 1;
            return Number(this.text.slice(start, this.pos));
        };
        var p = new Parser("  12.5 ");
        var n = p.parseNumber();
        var p2 = new Parser("abc");
        [
            n, p.pos, p.peek(), p2.text, p2.pos,
            p instanceof Parser, p2 instanceof Parser, typeof Parser
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Number(12.5));
    assert_eq!(v[1], QmlValue::Number(6.0));
    assert_eq!(v[2], QmlValue::String(String::new()));
    assert_eq!(v[3], QmlValue::String("abc".to_string()));
    assert_eq!(v[4], QmlValue::Number(0.0));
    assert_eq!(v[5], QmlValue::Bool(true));
    assert_eq!(v[6], QmlValue::Bool(true));
    assert_eq!(v[7], QmlValue::String("function".to_string()));
}

#[test]
fn classes_inheritance_getters_and_statics() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        class Animal {
            constructor(name) { this.name = name; }
            speak() { return this.name + " makes a sound"; }
            get label() { return "[" + this.name + "]"; }
            static kind() { return "animal"; }
        }
        class Dog extends Animal {
            speak() { return this.name + " barks"; }
        }
        class Counter {
            constructor(start = 0) { this.v = start; }
            get value() { return this.v; }
            set value(next) { this.v = next; }
            inc() { this.v += 1; return this; }
            static create(n) { return new Counter(n); }
        }
        var d = new Dog("Rex");
        var c = Counter.create(5);
        c.value = 10;
        c.inc(); c.inc();
        var c2 = c;
        [
            d.name, d.speak(), d.label,
            Animal.kind(), d instanceof Dog, d instanceof Animal,
            c.value, c2.value, c2 instanceof Counter,
            typeof Dog, Dog.name
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::String("Rex".to_string()));
    assert_eq!(v[1], QmlValue::String("Rex barks".to_string()));
    assert_eq!(v[2], QmlValue::String("[Rex]".to_string()));
    assert_eq!(v[3], QmlValue::String("animal".to_string()));
    assert_eq!(v[4], QmlValue::Bool(true));
    assert_eq!(v[5], QmlValue::Bool(true));
    assert_eq!(v[6], QmlValue::Number(12.0));
    assert_eq!(v[7], QmlValue::Number(12.0));
    assert_eq!(v[8], QmlValue::Bool(true));
    assert_eq!(v[9], QmlValue::String("function".to_string()));
    assert_eq!(v[10], QmlValue::String("Dog".to_string()));
}

#[test]
fn exceptions_throw_any_value_error_objects_and_finally() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var log = "";
        function testThrow(value) {
            try {
                throw value;
            } catch (e) {
                return e;
            }
        }
        var err = new Error("boom");
        var caughtMsg = "";
        try {
            throw err;
        } catch (e) {
            caughtMsg = e.message + "|" + e.name + "|" + String(e);
        }
        var obj = { code: 7 };
        var caughtObj = testThrow(obj);
        var caughtString = testThrow("oops");
        var caughtNumber = testThrow(42);
        var fin = [];
        function finReturn() {
            try { return "try"; } finally { fin.push("finally"); }
        }
        function finOverride() {
            try { return "try"; } finally { return "finally"; }
        }
        function throwFinally() {
            try { log += "a"; throw new TypeError("bad"); }
            catch (e) { log += "b" + e.message; }
            finally { log += "c"; }
        }
        throwFinally();
        var uncaught = "";
        try {
            try { throw new RangeError("range"); } finally { fin.push("inner"); }
        } catch (e) { uncaught = e.name + ":" + e.message; }
        [
            err.message, err.name, err instanceof Error,
            caughtMsg,
            caughtObj.code,
            caughtString, caughtNumber,
            finReturn(), fin.join(","), finOverride(),
            log, uncaught,
            typeof String({}), String({}), String(null), String(undefined), String(NaN), String(Infinity)
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::String("boom".to_string()));
    assert_eq!(v[1], QmlValue::String("Error".to_string()));
    assert_eq!(v[2], QmlValue::Bool(true));
    assert_eq!(v[3], QmlValue::String("boom|Error|Error: boom".to_string()));
    assert_eq!(v[4], QmlValue::Number(7.0));
    assert_eq!(v[5], QmlValue::String("oops".to_string()));
    assert_eq!(v[6], QmlValue::Number(42.0));
    assert_eq!(v[7], QmlValue::String("try".to_string()));
    assert_eq!(v[8], QmlValue::String("inner,finally".to_string()));
    assert_eq!(v[9], QmlValue::String("finally".to_string()));
    assert_eq!(v[10], QmlValue::String("abbadc".to_string()));
    assert_eq!(v[11], QmlValue::String("RangeError:range".to_string()));
    assert_eq!(v[12], QmlValue::String("string".to_string()));
    assert_eq!(v[13], QmlValue::String("[object Object]".to_string()));
    assert_eq!(v[14], QmlValue::String("null".to_string()));
    assert_eq!(v[15], QmlValue::String("undefined".to_string()));
    assert_eq!(v[16], QmlValue::String("NaN".to_string()));
    assert_eq!(v[17], QmlValue::String("Infinity".to_string()));
}

#[test]
fn regex_methods_and_flags_work() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var re = /(\d+)-(\d+)/g;
        var text = "a 12-34 b 56-78 c";
        var first = re.exec(text);
        var second = re.exec(text);
        var third = re.exec(text);
        var lastIndexAfter = re.lastIndex;
        var missing = /xyz/.exec("abc");
        var tested = /^abc$/i.test("ABC");
        var globalMatches = "a1b22c333".match(/\d+/g);
        var single = "abc123".match(/([a-z]+)(\d+)/);
        var allMatches = "x1y2".matchAll(/([a-z])(\d)/g);
        var searchIndex = "hello world".search(/world/);
        var splitParts = "a1b22c".split(/(\d+)/);
        var replaced = "a1b2".replace(/\d/g, function(m) { return "[" + m + "]"; });
        var replaced2 = "foo bar".replace(/(\w+)/, "$1!");
        var replacedAll = "a-b-a".replaceAll("a", "X");
        var onlyFirst = "a-b-a".replace("a", "X");
        var flags = /x/gi;
        [
            first[0], first[1], first[2],
            second[0], second[1], second[2],
            third === null,
            lastIndexAfter,
            missing === null,
            tested,
            globalMatches.join("|"),
            single[0], single[1], single[2],
            allMatches.length, allMatches[1][0], allMatches[1][1], allMatches[1][2],
            searchIndex,
            splitParts.join("|"),
            replaced, replaced2, replacedAll, onlyFirst,
            flags.global, flags.ignoreCase, flags.source,
            String(/ab+c/i)
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::String("12-34".to_string()));
    assert_eq!(v[1], QmlValue::String("12".to_string()));
    assert_eq!(v[2], QmlValue::String("34".to_string()));
    assert_eq!(v[3], QmlValue::String("56-78".to_string()));
    assert_eq!(v[4], QmlValue::String("56".to_string()));
    assert_eq!(v[5], QmlValue::String("78".to_string()));
    assert_eq!(v[6], QmlValue::Bool(true));
    assert_eq!(v[7], QmlValue::Number(0.0));
    assert_eq!(v[8], QmlValue::Bool(true));
    assert_eq!(v[9], QmlValue::Bool(true));
    assert_eq!(v[10], QmlValue::String("1|22|333".to_string()));
    assert_eq!(v[11], QmlValue::String("abc123".to_string()));
    assert_eq!(v[12], QmlValue::String("abc".to_string()));
    assert_eq!(v[13], QmlValue::String("123".to_string()));
    assert_eq!(v[14], QmlValue::Number(2.0));
    assert_eq!(v[15], QmlValue::String("y2".to_string()));
    assert_eq!(v[16], QmlValue::String("y".to_string()));
    assert_eq!(v[17], QmlValue::String("2".to_string()));
    assert_eq!(v[18], QmlValue::Number(6.0));
    assert_eq!(v[19], QmlValue::String("a|1|b|22|c".to_string()));
    assert_eq!(v[20], QmlValue::String("a[1]b[2]".to_string()));
    assert_eq!(v[21], QmlValue::String("foo! bar".to_string()));
    assert_eq!(v[22], QmlValue::String("X-b-X".to_string()));
    assert_eq!(v[23], QmlValue::String("X-b-a".to_string()));
    assert_eq!(v[24], QmlValue::Bool(true));
    assert_eq!(v[25], QmlValue::Bool(true));
    assert_eq!(v[26], QmlValue::String("x".to_string()));
    assert_eq!(v[27], QmlValue::String("/ab+c/i".to_string()));
}

#[test]
fn string_and_number_methods_and_conversions() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var s = "  Hello World  ";
        var n = 123.456;
        [
            s.trim(), s.trimStart(), s.trimEnd(),
            "abc".toUpperCase(), "ABC".toLowerCase(),
            "abc".startsWith("ab"), "abc".endsWith("bc"),
            "abc".includes("b"), "abcabc".indexOf("bc", 2),
            "abcabc".lastIndexOf("bc"),
            "abcdef".slice(1, 4), "abcdef".substring(4, 1), "abcdef".substr(-2, 1),
            "a,b,c".split(",").join("/"), "a,b,c".split(",", 2).join("/"),
            "ab".repeat(3), "5".padStart(3, "0"), "5".padEnd(3, "."),
            "hello".charAt(1), "hello".charCodeAt(0), "hello".at(-1),
            "hello".codePointAt(0), "abc".concat("d", 1),
            "áé".normalize("NFD").replace(/[\u0300-\u036f]/g, ""),
            (255).toString(16), (10).toString(2), (1.2345).toFixed(2),
            (123.456).toPrecision(5), (0.000123).toPrecision(2),
            (255).toString(16).toUpperCase(),
            Number("12"), Number("0x10"), Number(""), Number(null), Number(undefined),
            Number("Infinity"), Number("nope"),
            parseInt("12px"), parseInt("0x1f"), parseInt("ff", 16), parseInt("  -3"),
            parseFloat("3.14abc"), parseFloat("not"), parseFloat("2.5e2"),
            isNaN("abc"), isNaN(123), isFinite("12"), isFinite("abc"),
            Number.isFinite(1), Number.isFinite("1"), Number.isInteger(2), Number.isInteger(2.5),
            Number.isInteger(Infinity), Number.isNaN(NaN), Number.isNaN("x"),
            Number.parseInt("42x"), Number.parseFloat("2.5x")
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::String("Hello World".to_string()));
    assert_eq!(v[1], QmlValue::String("Hello World  ".to_string()));
    assert_eq!(v[2], QmlValue::String("  Hello World".to_string()));
    assert_eq!(v[3], QmlValue::String("ABC".to_string()));
    assert_eq!(v[4], QmlValue::String("abc".to_string()));
    assert_eq!(v[5], QmlValue::Bool(true));
    assert_eq!(v[6], QmlValue::Bool(true));
    assert_eq!(v[7], QmlValue::Bool(true));
    assert_eq!(v[8], QmlValue::Number(4.0));
    assert_eq!(v[9], QmlValue::Number(4.0));
    assert_eq!(v[10], QmlValue::String("bcd".to_string()));
    assert_eq!(v[11], QmlValue::String("bcd".to_string()));
    assert_eq!(v[12], QmlValue::String("e".to_string()));
    assert_eq!(v[13], QmlValue::String("a/b/c".to_string()));
    assert_eq!(v[14], QmlValue::String("a/b".to_string()));
    assert_eq!(v[15], QmlValue::String("ababab".to_string()));
    assert_eq!(v[16], QmlValue::String("005".to_string()));
    assert_eq!(v[17], QmlValue::String("5..".to_string()));
    assert_eq!(v[18], QmlValue::String("e".to_string()));
    assert_eq!(v[19], QmlValue::Number(104.0));
    assert_eq!(v[20], QmlValue::String("o".to_string()));
    assert_eq!(v[21], QmlValue::Number(104.0));
    assert_eq!(v[22], QmlValue::String("abcd1".to_string()));
    assert_eq!(v[23], QmlValue::String("ae".to_string()));
    assert_eq!(v[24], QmlValue::String("ff".to_string()));
    assert_eq!(v[25], QmlValue::String("1010".to_string()));
    assert_eq!(v[26], QmlValue::String("1.23".to_string()));
    assert_eq!(v[27], QmlValue::String("123.46".to_string()));
    assert_eq!(v[28], QmlValue::String("0.00012".to_string()));
    assert_eq!(v[29], QmlValue::String("FF".to_string()));
    assert_eq!(v[30], QmlValue::Number(12.0));
    assert_eq!(v[31], QmlValue::Number(16.0));
    assert_eq!(v[32], QmlValue::Number(0.0));
    assert_eq!(v[33], QmlValue::Number(0.0));
    assert!(matches!(v[34], QmlValue::Number(x) if x.is_nan()));
    assert_eq!(v[35], QmlValue::Number(f64::INFINITY));
    assert!(matches!(v[36], QmlValue::Number(x) if x.is_nan()));
    assert_eq!(v[37], QmlValue::Number(12.0));
    assert_eq!(v[38], QmlValue::Number(31.0));
    assert_eq!(v[39], QmlValue::Number(255.0));
    assert_eq!(v[40], QmlValue::Number(-3.0));
    assert_eq!(v[41], QmlValue::Number(3.14));
    assert!(matches!(v[42], QmlValue::Number(x) if x.is_nan()));
    assert_eq!(v[43], QmlValue::Number(250.0));
    assert_eq!(v[44], QmlValue::Bool(true));
    assert_eq!(v[45], QmlValue::Bool(false));
    assert_eq!(v[46], QmlValue::Bool(true));
    assert_eq!(v[47], QmlValue::Bool(false));
    assert_eq!(v[48], QmlValue::Bool(true));
    assert_eq!(v[49], QmlValue::Bool(false));
    assert_eq!(v[50], QmlValue::Bool(true));
    assert_eq!(v[51], QmlValue::Bool(false));
    assert_eq!(v[52], QmlValue::Bool(false));
    assert_eq!(v[53], QmlValue::Bool(true));
    assert_eq!(v[54], QmlValue::Bool(false));
    assert_eq!(v[55], QmlValue::Number(42.0));
    assert_eq!(v[56], QmlValue::Number(2.5));
}

#[test]
fn array_methods_and_statics_work() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var arr = [3, 1, 2];
        var pushLen = arr.push(4);
        var popped = arr.pop();
        var shifted = arr.shift();
        var unshiftLen = arr.unshift(9);
        var spliced = arr.splice(1, 1, 7, 8);
        var sorted = [10, 2, 1].slice().sort();
        var numeric = [10, 2, 1].slice().sort((a, b) => a - b);
        var filled = new Array(4).fill(0);
        filled.fill(5, 1, 3);
        var mapped = [1, 2, 3].map((x, i) => x * 10 + i);
        var filtered = [1, 2, 3, 4].filter(x => x % 2 === 0);
        var reduced = [1, 2, 3].reduce((a, b) => a + b, 0);
        var reducedRight = ["a", "b", "c"].reduceRight((a, b) => a + b);
        var found = [5, 8, 12].find(x => x > 6);
        var foundIdx = [5, 8, 12].findIndex(x => x > 6);
        var findLast = [1, 5, 8, 12].findLast(x => x < 10);
        var flat = [[1, [2]], 3].flat(2);
        var flatMap = [1, 2].flatMap(x => [x, x * 10]);
        var entries = ["a", "b"].entries();
        var keys = ["a", "b"].keys();
        var fromStr = Array.from("abc");
        var fromMap = Array.from([1, 2, 3], x => x * 2);
        var ofArr = Array.of(4, 5);
        [
            pushLen, popped, shifted, unshiftLen, arr.join(","), spliced.join(","),
            sorted.join(","), numeric.join(","), filled.join(","),
            mapped.join(","), filtered.join(","), reduced, reducedRight,
            found, foundIdx, findLast, flat.join(","), flatMap.join(","),
            entries.length, entries[1][0], entries[1][1], keys.join(","),
            Array.isArray([]), Array.isArray({}), fromStr.join(""), fromMap.join(","),
            ofArr.join(","), [1, 2, 3].includes(2), [NaN].includes(NaN),
            [1, 2, 1].lastIndexOf(1), [1, 2, 3].slice(-2).join(","),
            [1, 2].concat([3, 4], 5).join(","), [1, 2, 3].at(-1)
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Number(4.0));
    assert_eq!(v[1], QmlValue::Number(4.0));
    assert_eq!(v[2], QmlValue::Number(3.0));
    assert_eq!(v[3], QmlValue::Number(3.0));
    assert_eq!(v[4], QmlValue::String("9,7,8,2".to_string()));
    assert_eq!(v[5], QmlValue::String("1".to_string()));
    assert_eq!(v[6], QmlValue::String("1,10,2".to_string()));
    assert_eq!(v[7], QmlValue::String("1,2,10".to_string()));
    assert_eq!(v[8], QmlValue::String("0,5,5,0".to_string()));
    assert_eq!(v[9], QmlValue::String("10,21,32".to_string()));
    assert_eq!(v[10], QmlValue::String("2,4".to_string()));
    assert_eq!(v[11], QmlValue::Number(6.0));
    assert_eq!(v[12], QmlValue::String("cba".to_string()));
    assert_eq!(v[13], QmlValue::Number(8.0));
    assert_eq!(v[14], QmlValue::Number(1.0));
    assert_eq!(v[15], QmlValue::Number(8.0));
    assert_eq!(v[16], QmlValue::String("1,2,3".to_string()));
    assert_eq!(v[17], QmlValue::String("1,10,2,20".to_string()));
    assert_eq!(v[18], QmlValue::Number(2.0));
    assert_eq!(v[19], QmlValue::Number(1.0));
    assert_eq!(v[20], QmlValue::String("b".to_string()));
    assert_eq!(v[21], QmlValue::String("0,1".to_string()));
    assert_eq!(v[22], QmlValue::Bool(true));
    assert_eq!(v[23], QmlValue::Bool(false));
    assert_eq!(v[24], QmlValue::String("abc".to_string()));
    assert_eq!(v[25], QmlValue::String("2,4,6".to_string()));
    assert_eq!(v[26], QmlValue::String("4,5".to_string()));
    assert_eq!(v[27], QmlValue::Bool(true));
    assert_eq!(v[28], QmlValue::Bool(true));
    assert_eq!(v[29], QmlValue::Number(2.0));
    assert_eq!(v[30], QmlValue::String("2,3".to_string()));
    assert_eq!(v[31], QmlValue::String("1,2,3,4,5".to_string()));
    assert_eq!(v[32], QmlValue::Number(3.0));
}

#[test]
fn object_statics_and_json_edge_cases_work() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        const obj = { b: 2, a: 1 };
        const assigned = Object.assign({}, obj, { c: 3 });
        const entries = Object.entries(obj);
        const fromEntries = Object.fromEntries([["x", 1], ["y", 2]]);
        const proto = { inherited: 7 };
        const child = Object.create(proto);
        child.own = 1;
        const frozen = Object.freeze({ value: 4 });
        const desc = Object.getOwnPropertyDescriptor({ a: 1 }, "a");
        const sameNaN = Object.is(NaN, NaN);
        const has = Object.hasOwn(obj, "a");
        const json1 = JSON.stringify({ a: 1, b: [true, null, "x"], c: undefined });
        const json2 = JSON.stringify([undefined, NaN, Infinity, function() {}]);
        const json3 = JSON.stringify(undefined);
        const parsed = JSON.parse('{"n":1.5,"s":"a\\nb","arr":[1,2]}');
        [
            Object.keys(obj).join(","),
            Object.values(obj).join(","),
            entries[0][0], entries[0][1], entries[1][0], entries[1][1],
            assigned.a, assigned.b, assigned.c,
            fromEntries.x, fromEntries.y,
            child.own, child.inherited,
            frozen.value, Object.isFrozen(frozen),
            desc.value, desc.writable,
            sameNaN, Object.is(0, -0), has,
            json1, json2, typeof json3,
            parsed.n, parsed.s, parsed.arr[1],
            JSON.stringify("a\n\t\"\\b"),
            String([1, [2, 3], null, undefined])
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::String("a,b".to_string()));
    assert_eq!(v[1], QmlValue::String("1,2".to_string()));
    assert_eq!(v[2], QmlValue::String("a".to_string()));
    assert_eq!(v[3], QmlValue::Number(1.0));
    assert_eq!(v[4], QmlValue::String("b".to_string()));
    assert_eq!(v[5], QmlValue::Number(2.0));
    assert_eq!(v[6], QmlValue::Number(1.0));
    assert_eq!(v[7], QmlValue::Number(2.0));
    assert_eq!(v[8], QmlValue::Number(3.0));
    assert_eq!(v[9], QmlValue::Number(1.0));
    assert_eq!(v[10], QmlValue::Number(2.0));
    assert_eq!(v[11], QmlValue::Number(1.0));
    assert_eq!(v[12], QmlValue::Number(7.0));
    assert_eq!(v[13], QmlValue::Number(4.0));
    assert_eq!(v[14], QmlValue::Bool(true));
    assert_eq!(v[15], QmlValue::Number(1.0));
    assert_eq!(v[16], QmlValue::Bool(true));
    assert_eq!(v[17], QmlValue::Bool(true));
    assert_eq!(v[18], QmlValue::Bool(false));
    assert_eq!(v[19], QmlValue::Bool(true));
    assert_eq!(v[20], QmlValue::String("{\"a\":1,\"b\":[true,null,\"x\"]}".to_string()));
    assert_eq!(v[21], QmlValue::String("[null,null,null,null]".to_string()));
    assert_eq!(v[22], QmlValue::String("undefined".to_string()));
    assert_eq!(v[23], QmlValue::Number(1.5));
    assert_eq!(v[24], QmlValue::String("a\nb".to_string()));
    assert_eq!(v[25], QmlValue::Number(2.0));
    assert_eq!(v[26], QmlValue::String("\"a\\n\\t\\\"\\\\b\"".to_string()));
    assert_eq!(v[27], QmlValue::String("1,2,3,,".to_string()));
}

#[test]
fn kabuto_script_patterns_and_set_map_collections() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var HAS_OWN = Object.prototype.hasOwnProperty;
        function own(map, key) { return HAS_OWN.call(map, key); }
        var seen = Object.create(null);
        seen.a = true;
        seen.b = 5;
        var keys = Object.keys(seen).sort();
        // RegExp global exec loop as used by MusicPanel lyrics.
        var body = "[00:01.00]hello [00:02.50]world";
        var wre = /\[(\d+):(\d+)(?:\.(\d+))?\]/g;
        var stamps = [];
        var wm;
        while ((wm = wre.exec(body)) !== null) {
            stamps.push(wm[1] + ":" + wm[2] + ":" + (wm[3] === undefined ? "0" : wm[3]));
        }
        // ArtUrls regex exec.
        var match = /(?:youtube\.com\/watch\?(?:[^#]*&)?v=|youtu\.be\/)([A-Za-z0-9_-]{11})/.exec("https://youtu.be/dQw4w9WgXcQ");
        // Set dedupe used by test harnesses.
        var set = new Set(["a", "b", "a", "c"]);
        var fromSet = Array.from(set);
        var map = new Map();
        map.set("x", 1);
        map.set("y", 2);
        var iterated = [];
        map.forEach((value, key) => { iterated.push(key + "=" + value); });
        [
            own(seen, "a"), own(seen, "missing"),
            keys.join(","), seen.b,
            stamps.join("|"),
            match ? match[1] : "",
            set.size, set.has("a"), set.has("z"), fromSet.join(","),
            map.size, map.get("y"), map.has("x"), iterated.join(",")
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Bool(true));
    assert_eq!(v[1], QmlValue::Bool(false));
    assert_eq!(v[2], QmlValue::String("a,b".to_string()));
    assert_eq!(v[3], QmlValue::Number(5.0));
    assert_eq!(v[4], QmlValue::String("00:01:00|00:02:50".to_string()));
    assert_eq!(v[5], QmlValue::String("dQw4w9WgXcQ".to_string()));
    assert_eq!(v[6], QmlValue::Number(3.0));
    assert_eq!(v[7], QmlValue::Bool(true));
    assert_eq!(v[8], QmlValue::Bool(false));
    assert_eq!(v[9], QmlValue::String("a,b,c".to_string()));
    assert_eq!(v[10], QmlValue::Number(2.0));
    assert_eq!(v[11], QmlValue::Number(2.0));
    assert_eq!(v[12], QmlValue::Bool(true));
    assert_eq!(v[13], QmlValue::String("x=1,y=2".to_string()));
}

#[test]
fn class_constructors_super_fields_and_static_fields() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        class Base {
            static count = 7;
            label = "base";
            constructor(x) { this.x = x; }
            greet() { return "base:" + this.x; }
        }
        class Child extends Base {
            y = 2;
            constructor(x, y) { super(x); this.y = y; }
            greet() { return super.greet() + "|child:" + this.y; }
        }
        var c = new Child(3, 4);
        var base = new Base(9);
        [
            c.x, c.y, c.label, c.greet(),
            base.x, base.greet(),
            Base.count,
            c instanceof Child, c instanceof Base, base instanceof Child
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Number(3.0));
    assert_eq!(v[1], QmlValue::Number(4.0));
    assert_eq!(v[2], QmlValue::String("base".to_string()));
    assert_eq!(v[3], QmlValue::String("base:3|child:4".to_string()));
    assert_eq!(v[4], QmlValue::Number(9.0));
    assert_eq!(v[5], QmlValue::String("base:9".to_string()));
    assert_eq!(v[6], QmlValue::Number(7.0));
    assert_eq!(v[7], QmlValue::Bool(true));
    assert_eq!(v[8], QmlValue::Bool(true));
    assert_eq!(v[9], QmlValue::Bool(false));
}

#[test]
fn object_accessors_values_entries_define_property_and_delete() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        const o = {
            _v: 1,
            get v() { return this._v + 10; },
            set v(next) { this._v = next; }
        };
        const values1 = Object.values(o);
        const entries1 = Object.entries(o);
        o.v = 5;
        const values2 = Object.values(o);
        const target = { a: 1 };
        Object.defineProperty(target, "x", {
            get() { return this.a * 3; },
            enumerable: true
        });
        const targetValue = target.x;
        const targetKeys = Object.keys(target).join(",");
        Object.defineProperty(target, "y", { value: 9, enumerable: true });
        const assigned = Object.assign(target, { b: 2 });
        const deleted = delete o.v;
        const afterDelete = typeof o.v;
        const toStrings = [
            Object.prototype.toString.call([]),
            Object.prototype.toString.call({}),
            Object.prototype.toString.call("s"),
            Object.prototype.toString.call(1),
            Object.prototype.toString.call(null),
            Object.prototype.toString.call(/x/)
        ];
        [
            values1[0], entries1.length, entries1[1][0], entries1[1][1],
            values2[1], targetValue, targetKeys, target.y,
            assigned.b, target.b,
            deleted, afterDelete,
            toStrings.join("|")
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Number(1.0));
    assert_eq!(v[1], QmlValue::Number(2.0));
    assert_eq!(v[2], QmlValue::String("v".to_string()));
    assert_eq!(v[3], QmlValue::Number(11.0));
    assert_eq!(v[4], QmlValue::Number(15.0));
    assert_eq!(v[5], QmlValue::Number(3.0));
    assert_eq!(v[6], QmlValue::String("a,x".to_string()));
    assert_eq!(v[7], QmlValue::Number(9.0));
    assert_eq!(v[8], QmlValue::Number(2.0));
    assert_eq!(v[9], QmlValue::Number(2.0));
    assert_eq!(v[10], QmlValue::Bool(true));
    assert_eq!(v[11], QmlValue::String("undefined".to_string()));
    assert_eq!(
        v[12],
        QmlValue::String(
            "[object Array]|[object Object]|[object String]|[object Number]|[object Null]|[object RegExp]"
                .to_string()
        )
    );
}

#[test]
fn iteration_destructuring_optional_chaining_and_array_like_helpers() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        const obj = {
            x: 4,
            getX() { return this.x; },
            nested: { fn(v) { return this.k + v; }, k: 10 }
        };
        const missing = null;
        const optional1 = obj?.getX?.();
        const optional2 = obj?.nested?.fn?.(5);
        const optional3 = missing?.nested.fn(1);
        const pairs = [];
        for (const [k, v] of Object.entries({ a: 1, b: 2 })) {
            pairs.push(k + ":" + v);
        }
        const setItems = [];
        for (const item of new Set([1, 2, 3])) setItems.push(item);
        const stringItems = [];
        for (const ch of "ab") stringItems.push(ch);
        const mapItems = [];
        const m = new Map([["k", 7]]);
        for (const [k, v] of m) mapItems.push(k + "=" + v);
        const inKeys = [];
        for (const k in { x: 1, y: 2 }) inKeys.push(k);
        const arrayLike = { 0: "a", 1: "b", length: 2 };
        const joined = Array.prototype.join.call(arrayLike, "-");
        const fromLike = Array.from(arrayLike);
        let switched = "";
        switch (2) {
            case 1: switched = "one"; break;
            case 2: switched += "two";
            case 3: switched += "three"; break;
            default: switched = "other";
        }
        let dw = 0;
        do { dw += 1; } while (dw < 3);
        [
            optional1, optional2, optional3 === undefined,
            pairs.join(","), setItems.join(","), stringItems.join(""),
            mapItems.join(","), inKeys.sort().join(","),
            joined, fromLike.join(""),
            switched, dw,
            Number.MAX_SAFE_INTEGER > 0, Number.EPSILON > 0,
            Number.POSITIVE_INFINITY === Infinity, Number.isNaN(Number.NaN)
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Number(4.0));
    assert_eq!(v[1], QmlValue::Number(15.0));
    assert_eq!(v[2], QmlValue::Bool(true));
    assert_eq!(v[3], QmlValue::String("a:1,b:2".to_string()));
    assert_eq!(v[4], QmlValue::String("1,2,3".to_string()));
    assert_eq!(v[5], QmlValue::String("ab".to_string()));
    assert_eq!(v[6], QmlValue::String("k=7".to_string()));
    assert_eq!(v[7], QmlValue::String("x,y".to_string()));
    assert_eq!(v[8], QmlValue::String("a-b".to_string()));
    assert_eq!(v[9], QmlValue::String("ab".to_string()));
    assert_eq!(v[10], QmlValue::String("twothree".to_string()));
    assert_eq!(v[11], QmlValue::Number(3.0));
    assert_eq!(v[12], QmlValue::Bool(true));
    assert_eq!(v[13], QmlValue::Bool(true));
    assert_eq!(v[14], QmlValue::Bool(true));
    assert_eq!(v[15], QmlValue::Bool(true));
}

#[test]
fn json_stringify_getters_pretty_replacer_and_dates() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        const withGetter = { get x() { return 5; }, y: 2 };
        const jsonGetter = JSON.stringify(withGetter);
        const pretty = JSON.stringify({ a: 1, b: [2] }, null, 2);
        const replaced = JSON.stringify({ a: 1, b: 2 }, function(k, v) {
            return typeof v === "number" ? v * 2 : v;
        });
        const picked = JSON.stringify({ a: 1, b: 2, c: 3 }, ["a", "c"]);
        const date = new Date(0);
        const jsonDate = JSON.stringify(date);
        const jsonRegex = JSON.stringify(/x/g);
        const parsed = JSON.parse("[1, true, null, \"x\"]");
        const nested = JSON.parse('{"a":{"b":[1,2]}}');
        const badInputs = [];
        function isBad(text) {
            try { JSON.parse(text); return false; } catch (e) { return e instanceof Error; }
        }
        badInputs.push(isBad(""), isBad("{"), isBad("[1,]"), isBad("01"), isBad("true x"));
        [
            jsonGetter,
            pretty,
            replaced,
            picked,
            jsonDate,
            jsonRegex,
            parsed.length, parsed[1], parsed[3],
            nested.a.b[1],
            badInputs.join(",")
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::String("{\"x\":5,\"y\":2}".to_string()));
    assert_eq!(
        v[1],
        QmlValue::String("{\n  \"a\": 1,\n  \"b\": [\n    2\n  ]\n}".to_string())
    );
    assert_eq!(v[2], QmlValue::String("{\"a\":2,\"b\":4}".to_string()));
    assert_eq!(v[3], QmlValue::String("{\"a\":1,\"c\":3}".to_string()));
    assert_eq!(v[4], QmlValue::String("\"1970-01-01T00:00:00.000Z\"".to_string()));
    assert_eq!(v[5], QmlValue::String("{}".to_string()));
    assert_eq!(v[6], QmlValue::Number(4.0));
    assert_eq!(v[7], QmlValue::Bool(true));
    assert_eq!(v[8], QmlValue::String("x".to_string()));
    assert_eq!(v[9], QmlValue::Number(2.0));
    assert_eq!(v[10], QmlValue::String("true,true,true,true,true".to_string()));
}

#[test]
fn regex_edge_cases_and_string_replace_variants() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var re = /a/g;
        var t1 = re.test("aa");
        var li1 = re.lastIndex;
        var t2 = re.test("aa");
        var li2 = re.lastIndex;
        var t3 = re.test("aa");
        var li3 = re.lastIndex;
        var unicodeRe = /\u0041+/;
        var uTest = unicodeRe.test("AAA");
        var dollar = "abc".replace("b", "[$&]");
        var cb = "a1b2".replace(/\d/g, (m, offset) => "(" + m + ":" + offset + ")");
        var cbAll = "x-x".replaceAll("x", (m, offset) => m.toUpperCase() + offset);
        var emptyAll = "ab".replaceAll("", "-");
        var matchAll = [];
        for (const m of "a1b2".matchAll(/([a-z])(\d)/g)) {
            matchAll.push(m[0] + m[1] + m[2]);
        }
        var splitLimited = "a,b,c,d".split(",", 3);
        var stringPad = "x".padStart(4, "ab");
        var idx = "banana".indexOf("na", 3);
        var last = "banana".lastIndexOf("na", 3);
        var ends = "hello".endsWith("ell", 4);
        [
            t1, li1, t2, li2, t3, li3,
            uTest, dollar, cb, cbAll, emptyAll,
            matchAll.join("|"), splitLimited.join("|"),
            stringPad, idx, last, ends,
            "abc".at(-1), "abc".at(5) === undefined,
            "hello".slice(-3), "hello".substring(3, 1)
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Bool(true));
    assert_eq!(v[1], QmlValue::Number(1.0));
    assert_eq!(v[2], QmlValue::Bool(true));
    assert_eq!(v[3], QmlValue::Number(2.0));
    assert_eq!(v[4], QmlValue::Bool(false));
    assert_eq!(v[5], QmlValue::Number(0.0));
    assert_eq!(v[6], QmlValue::Bool(true));
    assert_eq!(v[7], QmlValue::String("a[b]c".to_string()));
    assert_eq!(v[8], QmlValue::String("a(1:1)b(2:3)".to_string()));
    assert_eq!(v[9], QmlValue::String("X0-X2".to_string()));
    assert_eq!(v[10], QmlValue::String("-a-b-".to_string()));
    assert_eq!(v[11], QmlValue::String("a1a1|b2b2".to_string()));
    assert_eq!(v[12], QmlValue::String("a|b|c".to_string()));
    assert_eq!(v[13], QmlValue::String("abax".to_string()));
    assert_eq!(v[14], QmlValue::Number(4.0));
    assert_eq!(v[15], QmlValue::Number(2.0));
    assert_eq!(v[16], QmlValue::Bool(true));
    assert_eq!(v[17], QmlValue::String("c".to_string()));
    assert_eq!(v[18], QmlValue::Bool(true));
    assert_eq!(v[19], QmlValue::String("llo".to_string()));
    assert_eq!(v[20], QmlValue::String("el".to_string()));
}

#[test]
fn reviver_unicode_escapes_and_class_errors() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        const revived = JSON.parse('{"a":1,"b":{"c":2},"drop":3}', function(k, v) {
            if (k === "drop") return undefined;
            if (typeof v === "number") return v * 10;
            return v;
        });
        class Box {
            constructor(v) { this.v = v; }
            get x() { return this.v; }
            static get total() { return 42; }
            static set total(next) { this.last = next; }
        }
        var b = new Box(3);
        Box.total = 9;
        var errorName = "";
        try {
            Box(1);
        } catch (e) {
            errorName = e.name;
        }
        [
            revived.a, revived.b.c, revived.drop === undefined,
            b.x, Box.total, Box.last, errorName,
            "\uD83D\uDE00".length, "\u00e9", `\u{1F600}`,
            String(new Date(0)), Number(new Date(1000))
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Number(10.0));
    assert_eq!(v[1], QmlValue::Number(20.0));
    assert_eq!(v[2], QmlValue::Bool(true));
    assert_eq!(v[3], QmlValue::Number(3.0));
    assert_eq!(v[4], QmlValue::Number(42.0));
    assert_eq!(v[5], QmlValue::Number(9.0));
    assert_eq!(v[6], QmlValue::String("TypeError".to_string()));
    assert_eq!(v[7], QmlValue::Number(1.0));
    assert_eq!(v[8], QmlValue::String("é".to_string()));
    assert_eq!(v[9], QmlValue::String("😀".to_string()));
    assert_eq!(v[10], QmlValue::String("1970-01-01T00:00:00.000Z".to_string()));
    assert_eq!(v[11], QmlValue::Number(1000.0));
}

#[test]
fn destructuring_member_targets_spread_getters_freeze_and_arguments() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var box = { a: 0, b: 0 };
        var arr = [0, 0];
        [box.a, arr[0]] = [4, 5];
        ({ a: box.b, b: arr[1] } = { a: 6, b: 7 });
        var spread = { ...{ get x() { return 8; }, y: 1 }, z: 2 };
        var frozen = Object.freeze({ a: 1 });
        frozen.a = 99;
        var obj = {};
        Object.defineProperty(obj, "hidden", { value: 1 });
        Object.defineProperty(obj, "shown", { value: 2, enumerable: true });
        function argsFn() { return arguments.length + ":" + arguments[1]; }
        var re1 = new RegExp(/ab/i);
        var re2 = new RegExp(/ab/i, "g");
        [
            box.a, box.b, arr[0], arr[1],
            spread.x, spread.y, spread.z,
            frozen.a, Object.keys(obj).join(","),
            argsFn("a", "b", "c"),
            re1.ignoreCase, re1.global, re2.ignoreCase, re2.global
        ];
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Number(4.0));
    assert_eq!(v[1], QmlValue::Number(6.0));
    assert_eq!(v[2], QmlValue::Number(5.0));
    assert_eq!(v[3], QmlValue::Number(7.0));
    assert_eq!(v[4], QmlValue::Number(8.0));
    assert_eq!(v[5], QmlValue::Number(1.0));
    assert_eq!(v[6], QmlValue::Number(2.0));
    assert_eq!(v[7], QmlValue::Number(1.0));
    assert_eq!(v[8], QmlValue::String("shown".to_string()));
    assert_eq!(v[9], QmlValue::String("3:b".to_string()));
    assert_eq!(v[10], QmlValue::Bool(true));
    assert_eq!(v[11], QmlValue::Bool(false));
    assert_eq!(v[12], QmlValue::Bool(false));
    assert_eq!(v[13], QmlValue::Bool(true));
}

#[test]
fn hoisting_member_receivers_and_callbacks_evaluate_once() {
    let mut js = MiniJs::new();
    let value = eval(
        &mut js,
        r#"
        var ref = declared;
        function declared() { return 1; }
        var firstIdentity = ref === declared;

        var receiverCalls = 0;
        function getArray() { receiverCalls += 1; return [1, 2]; }
        getArray().push(3);

        var callbackCalls = 0;
        function makeCallback() { callbackCalls += 1; return x => x * 2; }
        var mapped = [1, 2, 3].map(makeCallback());

        var target = { base: 4, add(a, b) { return this.base + a + b; } };
        var targetCalls = 0;
        function getTarget() { targetCalls += 1; return target; }
        var sum = Object.prototype.hasOwnProperty.call(getTarget(), "base")
            ? getTarget().add.call(getTarget(), 2, 3) : 0;

        [firstIdentity, receiverCalls, callbackCalls, mapped[2], targetCalls, sum]
        "#,
    );
    let QmlValue::Array(v) = value else { panic!("expected array"); };
    assert_eq!(v[0], QmlValue::Bool(true));
    assert_eq!(v[1], QmlValue::Number(1.0));
    assert_eq!(v[2], QmlValue::Number(1.0));
    assert_eq!(v[3], QmlValue::Number(6.0));
    assert_eq!(v[4], QmlValue::Number(3.0));
    assert_eq!(v[5], QmlValue::Number(9.0));
}
