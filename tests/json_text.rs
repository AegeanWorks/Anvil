use anvil::json::Json;

#[test]
fn text_form_escapes_and_round_trips() {
    let source = "{\"a\\\"b\":[1,-2,3.5,1e3,true,false,null,\"x\\\\y\\n\\r\\t\u{e9}z\"],\"\":{},\"k\":[]}";
    let value = Json::parse(source).unwrap();
    let text = value.to_text();
    assert_eq!(Json::parse(&text).unwrap(), value);
    assert_eq!(
        Json::Str("q\"\\\n\r\t\u{1}\u{1f}é😀".into()).to_text(),
        "\"q\\\"\\\\\\n\\r\\t\\u0001\\u001fé😀\""
    );
    assert_eq!(Json::Str(String::new()).to_text(), "\"\"");
    assert_eq!(Json::Arr(vec![Json::Int(1), Json::Null, Json::Bool(true), Json::Num(0.5)]).to_text(), "[1,null,true,0.5]");
    assert_eq!(Json::Obj(vec![("k".into(), Json::Obj(vec![]))]).to_text(), "{\"k\":{}}");
}

#[test]
fn reader_errors_keep_their_wording() {
    assert!(Json::parse("\"abc").unwrap_err().contains("unterminated"));
    assert!(Json::parse("\"a\u{1}b\"").unwrap_err().contains("control byte"));
    assert!(Json::parse("\"a\\").unwrap_err().contains("dangling escape"));
    assert!(Json::parse("\"a\\q\"").unwrap_err().contains("unsupported JSON escape"));
    assert_eq!(Json::parse("\"a\\n\\/\\\"\"").unwrap(), Json::Str("a\n/\"".into()));
}
