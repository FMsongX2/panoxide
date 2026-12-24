//! The built-in styles, as printed by `pandoc --print-highlight-style`.
//!
//! Each entry holds the text, background, line number and line number
//! background colors, then `Token foreground background flags` (`b`old,
//! `i`talic, `u`nderlined); `-` stands for "not set".

pub const NAMES: [&str; 8] =
    ["pygments", "tango", "espresso", "zenburn", "kate", "monochrome", "breezedark", "haddock"];

#[rustfmt::skip]
pub const STYLES: &[(&str, [&str; 4], &str)] = &[
    ("pygments", ["-", "-", "aaaaaa", "-"], "\
        Keyword 007020 - b;\
        DataType 902000 - -;\
        DecVal 40a070 - -;\
        BaseN 40a070 - -;\
        Float 40a070 - -;\
        Constant 880000 - -;\
        Char 4070a0 - -;\
        SpecialChar 4070a0 - -;\
        String 4070a0 - -;\
        VerbatimString 4070a0 - -;\
        SpecialString bb6688 - -;\
        Import 008000 - b;\
        Comment 60a0b0 - i;\
        Documentation ba2121 - i;\
        Annotation 60a0b0 - bi;\
        CommentVar 60a0b0 - bi;\
        Other 007020 - -;\
        Function 06287e - -;\
        Variable 19177c - -;\
        ControlFlow 007020 - b;\
        Operator 666666 - -;\
        BuiltIn 008000 - -;\
        Extension - - -;\
        Preprocessor bc7a00 - -;\
        Attribute 7d9029 - -;\
        Information 60a0b0 - bi;\
        Warning 60a0b0 - bi;\
        Alert ff0000 - b;\
        Error ff0000 - b;\
    "),
    ("tango", ["-", "f8f8f8", "aaaaaa", "-"], "\
        Keyword 204a87 - b;\
        DataType 204a87 - -;\
        DecVal 0000cf - -;\
        BaseN 0000cf - -;\
        Float 0000cf - -;\
        Constant 8f5902 - -;\
        Char 4e9a06 - -;\
        SpecialChar ce5c00 - b;\
        String 4e9a06 - -;\
        VerbatimString 4e9a06 - -;\
        SpecialString 4e9a06 - -;\
        Import - - -;\
        Comment 8f5902 - i;\
        Documentation 8f5902 - bi;\
        Annotation 8f5902 - bi;\
        CommentVar 8f5902 - bi;\
        Other 8f5902 - -;\
        Function 204a87 - b;\
        Variable 000000 - -;\
        ControlFlow 204a87 - b;\
        Operator ce5c00 - b;\
        Extension - - -;\
        Preprocessor 8f5902 - i;\
        Attribute 204a87 - -;\
        Information 8f5902 - bi;\
        Warning 8f5902 - bi;\
        Alert ef2929 - -;\
        Error a40000 - b;\
    "),
    ("espresso", ["bdae9d", "2a211c", "bdae9d", "2a211c"], "\
        Keyword 43a8ed - b;\
        DataType - - u;\
        DecVal 44aa43 - -;\
        BaseN 44aa43 - -;\
        Float 44aa43 - -;\
        Constant - - -;\
        Char 049b0a - -;\
        SpecialChar 049b0a - -;\
        String 049b0a - -;\
        VerbatimString 049b0a - -;\
        SpecialString 049b0a - -;\
        Import - - -;\
        Comment 0066ff - bi;\
        Documentation 0066ff - i;\
        Annotation 0066ff - bi;\
        Function ff9358 - b;\
        Variable - - -;\
        ControlFlow 43a8ed - b;\
        Operator - - -;\
        BuiltIn - - -;\
        Extension - - -;\
        Preprocessor - - b;\
        Attribute - - -;\
        Information 0066ff - bi;\
        Warning ffff00 - b;\
        Alert ffff00 - -;\
        Error ffff00 - b;\
    "),
    ("zenburn", ["cccccc", "303030", "-", "-"], "\
        Keyword f0dfaf - -;\
        DataType dfdfbf - -;\
        DecVal dcdccc - -;\
        BaseN dca3a3 - -;\
        Float c0bed1 - -;\
        Constant dca3a3 - b;\
        Char dca3a3 - -;\
        SpecialChar dca3a3 - -;\
        String cc9393 - -;\
        VerbatimString cc9393 - -;\
        SpecialString cc9393 - -;\
        Import - - -;\
        Comment 7f9f7f - -;\
        Documentation 7f9f7f - -;\
        Annotation 7f9f7f - b;\
        CommentVar 7f9f7f - b;\
        Other efef8f - -;\
        Function efef8f - -;\
        Variable - - -;\
        ControlFlow f0dfaf - -;\
        Operator f0efd0 - -;\
        BuiltIn - - -;\
        Extension - - -;\
        Preprocessor ffcfaf - b;\
        Attribute - - -;\
        Information 7f9f7f - b;\
        Warning 7f9f7f - b;\
        Alert ffcfaf - -;\
        Error c3bf9f - -;\
    "),
    ("kate", ["1f1c1b", "ffffff", "a0a0a0", "ffffff"], "\
        Keyword 1f1c1b - b;\
        DataType 0057ae - -;\
        DecVal b08000 - -;\
        BaseN b08000 - -;\
        Float b08000 - -;\
        Constant aa5500 - -;\
        Char 924c9d - -;\
        SpecialChar 3daee9 - -;\
        String bf0303 - -;\
        VerbatimString bf0303 - -;\
        SpecialString ff5500 - -;\
        Import ff5500 - -;\
        Comment 898887 - -;\
        Documentation 607880 - -;\
        Annotation ca60ca - -;\
        CommentVar 0095ff - -;\
        Other 006e28 - -;\
        Function 644a9b - -;\
        Variable 0057ae - -;\
        ControlFlow 1f1c1b - b;\
        Operator 1f1c1b - -;\
        BuiltIn 644a9b - b;\
        Extension 0095ff - b;\
        Preprocessor 006e28 - -;\
        Attribute 0057ae - -;\
        RegionMarker 0057ae e0e9f8 -;\
        Information b08000 - -;\
        Warning bf0303 - -;\
        Alert bf0303 f7e6e6 b;\
        Error bf0303 - u;\
        Normal 1f1c1b - -;\
    "),
    ("monochrome", ["-", "-", "-", "-"], "\
        Keyword - - b;\
        DataType - - u;\
        Comment - - i;\
        Documentation - - i;\
        Annotation - - i;\
        CommentVar - - i;\
        ControlFlow - - b;\
        Preprocessor - - b;\
        Information - - i;\
        Warning - - i;\
        Alert - - b;\
        Error - - b;\
    "),
    ("breezedark", ["cfcfc2", "232629", "7a7c7d", "232629"], "\
        Keyword cfcfc2 - b;\
        DataType 2980b9 - -;\
        DecVal f67400 - -;\
        BaseN f67400 - -;\
        Float f67400 - -;\
        Constant 27aeae - b;\
        Char 3daee9 - -;\
        SpecialChar 3daee9 - -;\
        String f44f4f - -;\
        VerbatimString da4453 - -;\
        SpecialString da4453 - -;\
        Import 27ae60 - -;\
        Comment 7a7c7d - -;\
        Documentation a43340 - -;\
        Annotation 3f8058 - -;\
        CommentVar 7f8c8d - -;\
        Other 27ae60 - -;\
        Function 8e44ad - -;\
        Variable 27aeae - -;\
        ControlFlow fdbc4b - b;\
        Operator cfcfc2 - -;\
        BuiltIn 7f8c8d - -;\
        Extension 0099ff - b;\
        Preprocessor 27ae60 - -;\
        Attribute 2980b9 - -;\
        RegionMarker 2980b9 153042 -;\
        Information c45b00 - -;\
        Warning da4453 - -;\
        Alert 95da4c 4d1f24 b;\
        Error da4453 - u;\
        Normal cfcfc2 - -;\
    "),
    ("haddock", ["-", "-", "aaaaaa", "-"], "\
        Keyword 0000ff - -;\
        Constant - - -;\
        Char 008080 - -;\
        SpecialChar 008080 - -;\
        String 008080 - -;\
        VerbatimString 008080 - -;\
        SpecialString 008080 - -;\
        Import - - -;\
        Comment 008000 - -;\
        Documentation 008000 - -;\
        Annotation 008000 - -;\
        CommentVar 008000 - -;\
        Other ff4000 - -;\
        Variable - - -;\
        ControlFlow 0000ff - -;\
        Operator - - -;\
        BuiltIn - - -;\
        Extension - - -;\
        Preprocessor ff4000 - -;\
        Attribute - - -;\
        Information 008000 - -;\
        Warning 008000 - b;\
        Alert ff0000 - -;\
        Error ff0000 - b;\
    "),
];
