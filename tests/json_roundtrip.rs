use anvil::json::Json;

#[test]
fn serialized_json_roundtrips_through_the_pure_parser() {
    let original = r#"{"edits":[{"layer":12,"value":{"scale":2.0},"names":["a","b"],"ok":true,"nothing":null}],"hash":3337}"#;
    let parsed = Json::parse(original).unwrap();
    let text = parsed.to_text();
    assert_eq!(Json::parse(&text).unwrap(), parsed, "serialized form must parse back identically");
    assert!(text.contains("\"scale\":2"));
    assert!(text.contains("\"hash\":3337"));

    let escaped = Json::Str("a\"b\\c\n\td".to_string()).to_text();
    assert_eq!(Json::parse(&escaped).unwrap().as_str(), Some("a\"b\\c\n\td"));
}
