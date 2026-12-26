//! The security classes a file states, read from small files written here in the form of AP203 and
//! AP242. Expected values are the texts and ids of the files.

use super::{SecurityClass, read};
use crate::p21;

fn exchange(entities: &str) -> p21::Exchange {
    let text = format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{entities}ENDSEC;\nEND-ISO-10303-21;\n");
    p21::parse(&text).unwrap()
}

fn class<'a>(level: &'a str, name: &'a str, purpose: &'a str, items: &[u64]) -> SecurityClass<'a> {
    SecurityClass { level, name, purpose, items: items.to_vec() }
}

/// Level, name, purpose and items as the file has them, from both kinds of assignment, a complex
/// instance and a short entity name.
#[test]
fn texts_and_items_are_the_files_own() {
    let file = exchange(
        "#1=SECURITY_CLASSIFICATION_LEVEL('confidential');\n\
         #2=SECURITY_CLASSIFICATION('Rule 7',' export controlled ',#1);\n\
         #3=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#2,(#40,#41));\n\
         #4=SCRCLS('','drawings only',#5);\n#5=SECURITY_CLASSIFICATION_LEVEL('secret');\n\
         #6=CC_DESIGN_SECURITY_CLASSIFICATION(#4,(#42));\n\
         #7=(APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT((#43))SECURITY_CLASSIFICATION_ASSIGNMENT(#4));\n",
    );
    let found = read(&file);
    assert_eq!(found, [class("confidential", "Rule 7", "export controlled", &[40, 41]), class("secret", "", "drawings only", &[42, 43])]);
    assert!(found.iter().all(|c| !c.is_bare()));
}

/// The record AP203 writers repeat for every part is one class, with each item once, in the place
/// of its first record.
#[test]
fn records_with_the_same_texts_are_one_class() {
    let mut entities = String::from("#1=SECURITY_CLASSIFICATION_LEVEL('unclassified');\n#2=SECURITY_CLASSIFICATION_LEVEL('secret');\n");
    for (id, name, level) in [(10, "", 1), (20, "Rule 7", 2), (30, " ", 1), (40, "", 1)] {
        entities += &format!("#{id}=SECURITY_CLASSIFICATION('{name}',$,#{level});\n");
        entities += &format!("#{}=CC_DESIGN_SECURITY_CLASSIFICATION(#{id},(#{},#99));\n", id + 1, id + 2);
    }
    let file = exchange(&entities);
    let found = read(&file);
    assert_eq!(found, [class("unclassified", "", "", &[12, 99, 32, 42]), class("secret", "Rule 7", "", &[22, 99])]);
    assert_eq!(found.iter().map(SecurityClass::is_bare).collect::<Vec<_>>(), [true, false]);
}

/// A class nothing assigns is still stated. What is missing or of another type is empty.
#[test]
fn broken_records_give_what_they_have() {
    assert_eq!(read(&exchange("#2=SECURITY_CLASSIFICATION('','export controlled',#1);\n")), [class("", "", "export controlled", &[])]);
    assert_eq!(read(&exchange("#1=SECURITY_CLASSIFICATION();\n")), [class("", "", "", &[])]);
    let odd = "#1=SECURITY_CLASSIFICATION(5,(#1),#1);\n#2=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#1,#3);\n\
               #3=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT();\n#4=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#1,('a',#9,$));\n\
               #5=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#77,(#8));\n";
    assert_eq!(read(&exchange(odd)), [class("", "", "", &[9])]);
    assert_eq!(read(&exchange("#1=SECURITY_CLASSIFICATION_LEVEL('secret');\n")), []);
}

/// A level of 20,000 characters that 1,000 classes share is held once, in the exchange: a file of
/// this kind with 1.5 MB would otherwise take 10 GB. Another record with the same level text is the
/// same class.
#[test]
fn classes_that_share_a_text_hold_no_copy_of_it() {
    let long = "x".repeat(20_000);
    let mut entities = format!("#1=SECURITY_CLASSIFICATION_LEVEL('{long}');\n#2=SECURITY_CLASSIFICATION_LEVEL(' {long}');\n");
    for k in 0..1_000 {
        entities += &format!("#{}=SECURITY_CLASSIFICATION('Rule {k}','',#{});\n", 10 + k, 1 + k % 2);
    }
    entities += "#2000=SECURITY_CLASSIFICATION('Rule 0','',#2);\n";
    let file = exchange(&entities);
    let found = read(&file);
    assert_eq!(found.len(), 1_000);
    let level = |id: u64| file.get(id).unwrap().record("SECURITY_CLASSIFICATION_LEVEL").unwrap()[0].as_str().unwrap();
    assert!(found.iter().all(|class| std::ptr::eq(class.level, level(1))), "each class points at the text of the file");
}
