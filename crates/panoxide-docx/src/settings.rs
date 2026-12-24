//! `word/settings.xml`.

use crate::xml::DECLARATION;
use panoxide_core::xml::Element;

/// Settings that are taken over, in the order of the schema. Those of notes
/// and formulas are left out.
const SETTINGS: &str = "writeProtection view zoom removePersonalInformation removeDateAndTime \
doNotDisplayPageBoundaries displayBackgroundShape printPostScriptOverText printFractionalCharacterWidth \
printFormsData embedTrueTypeFonts embedSystemFonts saveSubsetFonts saveFormsData mirrorMargins \
alignBordersAndEdges bordersDoNotSurroundHeader bordersDoNotSurroundFooter gutterAtTop hideSpellingErrors \
hideGrammaticalErrors activeWritingStyle proofState formsDesign attachedTemplate linkStyles \
stylePaneFormatFilter stylePaneSortMethod documentType mailMerge revisionView trackRevisions doNotTrackMoves \
doNotTrackFormatting documentProtection autoFormatOverride styleLockTheme styleLockQFSet defaultTabStop \
autoHyphenation consecutiveHyphenLimit hyphenationZone doNotHyphenateCaps showEnvelope summaryLength \
clickAndTypeStyle defaultTableStyle evenAndOddHeaders bookFoldRevPrinting bookFoldPrinting \
bookFoldPrintingSheets drawingGridHorizontalSpacing drawingGridVerticalSpacing \
displayHorizontalDrawingGridEvery displayVerticalDrawingGridEvery doNotUseMarginsForDrawingGridOrigin \
drawingGridHorizontalOrigin drawingGridVerticalOrigin doNotShadeFormData noPunctuationKerning \
characterSpacingControl printTwoOnOne strictFirstAndLastChars noLineBreaksAfter noLineBreaksBefore \
savePreviewPicture doNotValidateAgainstSchema saveInvalidXml ignoreMixedContent alwaysShowPlaceholderText \
doNotDemarcateInvalidXml saveXmlDataOnly useXSLTWhenSaving saveThroughXslt showXMLTags \
alwaysMergeEmptyNamespace updateFields hdrShapeDefaults compat docVars rsids attachedSchema themeFontLang \
clrSchemeMapping doNotIncludeSubdocsInStats doNotAutoCompressPictures forceUpgrade captions \
readModeInkLockDown smartTagType shapeDefaults doNotEmbedSmartTags decimalSymbol listSeparator";

/// The user's settings, with those of the default document where they are missing.
pub fn merge(default: &Element, user: &Element) -> String {
    let (start, end) = crate::shell(default);
    let mut s = format!("{DECLARATION}{start}");
    for name in SETTINGS.split_whitespace() {
        let find = |root: &Element| root.child(name).filter(|e| e.prefix.as_deref() == Some("w")).map(Element::to_xml);
        if let Some(e) = find(user).or_else(|| find(default)) {
            s += &e;
        }
    }
    s + &end
}
