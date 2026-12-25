//! The security classes a file states, read from small files written here in the form of AP203 and
//! AP242. Expected values are the texts and ids of the files.

use super::{SecurityClass, read};
use crate::p21;

fn classes(entities: &str) -> Vec<SecurityClass> {
    let text = format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{entities}ENDSEC;\nEND-ISO-10303-21;\n");
    read(&p21::parse(&text).unwrap())
}

fn class(level: &str, name: &str, purpose: &str, items: &[u64]) -> SecurityClass {
    SecurityClass { level: level.into(), name: name.into(), purpose: purpose.into(), items: items.to_vec() }
}

/// Level, name, purpose and items as the file has them, from both kinds of assignment, a complex
/// instance and a short entity name.
#[test]
fn texts_and_items_are_the_files_own() {
    let found = classes(
        "#1=SECURITY_CLASSIFICATION_LEVEL('confidential');\n\
         #2=SECURITY_CLASSIFICATION('Rule 7',' export controlled ',#1);\n\
         #3=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#2,(#40,#41));\n\
         #4=SCRCLS('','drawings only',#5);\n#5=SECURITY_CLASSIFICATION_LEVEL('secret');\n\
         #6=CC_DESIGN_SECURITY_CLASSIFICATION(#4,(#42));\n\
         #7=(APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT((#43))SECURITY_CLASSIFICATION_ASSIGNMENT(#4));\n",
    );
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
    let found = classes(&entities);
    assert_eq!(found, [class("unclassified", "", "", &[12, 99, 32, 42]), class("secret", "Rule 7", "", &[22, 99])]);
    assert_eq!(found.iter().map(SecurityClass::is_bare).collect::<Vec<_>>(), [true, false]);
}

/// A class nothing assigns is still stated. What is missing or of another type is empty.
#[test]
fn broken_records_give_what_they_have() {
    assert_eq!(classes("#2=SECURITY_CLASSIFICATION('','export controlled',#1);\n"), [class("", "", "export controlled", &[])]);
    assert_eq!(classes("#1=SECURITY_CLASSIFICATION();\n"), [class("", "", "", &[])]);
    let odd = "#1=SECURITY_CLASSIFICATION(5,(#1),#1);\n#2=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#1,#3);\n\
               #3=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT();\n#4=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#1,('a',#9,$));\n\
               #5=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#77,(#8));\n";
    assert_eq!(classes(odd), [class("", "", "", &[9])]);
    assert_eq!(classes("#1=SECURITY_CLASSIFICATION_LEVEL('secret');\n"), []);
}
