use crate::support::{zip, Reader};

#[test]
fn step() {
    let mut reader = Reader::new();
    let data = r"#1=PRODUCT('Front lid v3','Front lid',$,(#2));
#2 = PRODUCT ( 'Hub:1',
 'It''s round', '', (#3));
#3=MANIFOLD_SOLID_BREP('\X2\041A0430043F0430043A\X0\',#4);#5=MANIFOLD_SOLID_BREP('Body12',#4);
#6=MANIFOLD_SOLID_BREP('Boss-Extrude2',#4);#7=PRODUCT_DEFINITION('design','x',#1,#2);";
    assert_eq!(reader.names("a.step", data), ["Front lid", "Hub", "It's round", "Капак"]);
    // "Гайка" as older programs write it on a PC with Cyrillic letters
    let old = [b"PRODUCT('", &[0xc3, 0xe0, 0xe9, 0xea, 0xe0][..], b"','',$)"].concat();
    assert_eq!(reader.names("a.stp", old), ["Гайка"]);
    assert!(reader.names("a.stp", "nothing").is_empty());
}

#[test]
fn three_mf() {
    let mut reader = Reader::new();
    let data = zip(&[
        ("3D/3dmodel.model", br#"<model><metadata name="Title">Gear &amp; rack</metadata><object id="1" type="model" name="Tail adaptor.STEP"/></model>"#),
        ("Metadata/model_settings.config", br#"<metadata key="name" value="Handle"/>"#),
    ]);
    let mut found = reader.names("a.3mf", data);
    found.sort();
    assert_eq!(found, ["Gear & rack", "Handle", "Tail adaptor"]);
    assert!(reader.names("a.3mf", "broken").is_empty());
}
