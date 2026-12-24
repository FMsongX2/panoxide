//! Words that pandoc inserts into documents, by language.
//!
//! Collected by observing the output of the reference binary.

use crate::lang::Lang;
use crate::Env;

/// A translatable term, in the order of the columns of [`TRANSLATIONS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Term {
    Abstract,
    Bibliography,
    Cc,
    Chapter,
    Contents,
    Encl,
    Figure,
    Glossary,
    Index,
    Listing,
    ListOfFigures,
    ListOfTables,
    Page,
    Part,
    Preface,
    Proof,
    References,
    See,
    SeeAlso,
    Table,
    To,
}

/// The term in the language given by a `lang` value such as `de-AT`; `None`
/// if there is no translation. More specific tags win over the bare language.
pub fn translate(lang: &str, term: Term) -> Option<&'static str> {
    row(lang)?[term as usize]
}

fn row(lang: &str) -> Option<&'static [Option<&'static str>; TERMS]> {
    let mut parts = lang.split(['-', '_']);
    let language = parts.next()?.to_ascii_lowercase();
    let find = |tag: &str| TRANSLATIONS.binary_search_by_key(&tag, |r| r.0).ok().map(|i| &TRANSLATIONS[i].1);
    parts
        .find_map(|p| match p.len() {
            2 => find(&format!("{language}-{}", p.to_ascii_uppercase())),
            4 => find(&format!("{language}-{}{}", p[..1].to_ascii_uppercase(), p[1..].to_ascii_lowercase())),
            _ => None,
        })
        .or_else(|| find(&language))
}

/// The terms of a language as a YAML file, like pandoc's `translations/de.yaml`.
pub fn yaml(tag: &str) -> Option<String> {
    use Term::*;
    const ALL: [Term; TERMS] = [
        Abstract,
        Bibliography,
        Cc,
        Chapter,
        Contents,
        Encl,
        Figure,
        Glossary,
        Index,
        Listing,
        ListOfFigures,
        ListOfTables,
        Page,
        Part,
        Preface,
        Proof,
        References,
        See,
        SeeAlso,
        Table,
        To,
    ];
    let i = TRANSLATIONS.binary_search_by_key(&tag, |r| r.0).ok()?;
    let terms = ALL.iter().zip(&TRANSLATIONS[i].1);
    Some(terms.filter_map(|(t, w)| w.map(|w| format!("{t:?}: {w}\n"))).collect())
}

/// Like [`translate`], in English without a valid language. Warns about a missing
/// translation, for which the result is empty.
pub fn term(env: &mut Env, lang: Option<&str>, term: Term) -> &'static str {
    let lang = lang.filter(|l| Lang::parse(l).is_some()).unwrap_or("en");
    // As in `Lang`, anything after white space is ignored.
    let lang = lang.split(char::is_whitespace).next().unwrap_or(lang);
    if row(lang).is_none() {
        let base = lang.split(['-', '_']).next().unwrap_or(lang);
        let warning =
            format!("Could not load translations for {}\n  translations/{base}.yaml: ", lang.replace('_', "-"));
        if !env.warnings.contains(&warning) {
            env.warn(warning);
        }
    }
    translate(lang, term).unwrap_or_else(|| {
        env.warn(format!("The term {term:?} has no translation defined."));
        ""
    })
}

const TERMS: usize = 21;

/// Language tag and terms, sorted by tag.
#[rustfmt::skip]
const TRANSLATIONS: &[(&str, [Option<&str>; TERMS])] = &[
    ("af", [Some("Samevatting"), Some("Bibliografie"), Some("a.a."), Some("Hoofstuk"), Some("Inhoudsopgawe"), Some("Bylae(n)"), Some("Figuur"), None, Some("Inhoud"), None, Some("Lys van figure"), Some("Lys van tabelle"), Some("Bladsy"), Some("Deel"), Some("Voorwoord"), Some("Bewys"), Some("Verwysings"), Some("sien"), Some("sien ook"), Some("Tabel"), Some("Aan")]),
    ("am", [Some("አኅጽተሮ ጽሁፍ"), Some("ቢዋ መጽሃፍት"), Some("ግልባጭ"), Some("ክፍል"), Some("ይዘት"), Some("አባሪዎች"), Some("ሥዕል"), None, Some("ምህጻር ቃል"), None, Some("የሥዕችሎ ማውጫ"), Some("የሰንጠዥረ ማውጫ"), Some("ገጽ"), Some("ንዑስ ክፍል"), Some("መቅድም"), Some("ማረጋገጫ"), Some("የነሥ ጹሁፍ ምንጭ"), Some("ይመልከቱ"), Some("ይህምን ይመልከቱ"), Some("ሰንጠረዥ"), Some("ለ")]),
    ("ar", [Some("ملخص"), Some("المصادر"), Some("نسخة ل\u{202C}"), Some("باب"), Some("المحتويات"), Some("المرفقات"), Some("شكل"), Some("قاموس"), Some("الفهرس"), None, Some("قائمة الأشكال"), Some("قائمة الجداول"), Some("صفحة"), Some("القسم"), Some("مدخل"), Some("برهان"), Some("المراجع"), Some("راجع"), Some("راجع أيضًا"), Some("جدول"), Some("إلى")]),
    ("as", [Some("মূলভাৱ"), Some("তথ্যসূত্ৰ"), Some("প্ৰতিলিপি"), Some("অধ্যায়"), Some("সমল"), Some("সংযোজিত"), Some("চিত্ৰ"), Some("অৰ্থকোষ"), Some("বিষয়সূচী"), None, Some("চিত্ৰসূচী"), Some("তালিকাসূচী"), Some("পৃষ্ঠা"), Some("অংশ"), Some("পাতনি"), Some("প্ৰমাণ"), Some("প্ৰসংগ"), Some("চাওক"), Some("ও"), Some("তালিকা"), Some("মুখে")]),
    ("ast", [Some("Sumariu"), Some("Bibliografía"), Some("cc"), Some("Capítulu"), Some("Conteníu"), Some("incl."), Some("Figura"), Some("Glosariu"), Some("Índiz"), None, Some("Llista de figures"), Some("Llista de tables"), Some("Páxina"), Some("Parte"), Some("Entamu"), Some("Demostración"), Some("Referencies"), Some("ver"), Some("ver tamién"), Some("Tabla"), Some("Pa")]),
    ("az", [Some("Annotasiya"), Some("Ədəbiyyat"), Some("cc"), Some("Fəsil"), Some("Mündəricat"), Some("encl"), Some("Şəkil"), Some("Terminlər lüğəti"), Some("Mövzu göstəricisi"), None, Some("Şəkillərin siyahısı"), Some("Cədvəllərin siyahısı"), Some("səh."), Some("Hissə"), Some("Ön söz"), Some("İsbatı"), Some("Ədəbiyyat"), Some("baxın"), Some("həmçinin baxın"), Some("Cədvəl"), Some("To")]),
    ("be", [Some("Анатацыя"), Some("Літаратура"), Some("зых."), Some("Глава"), Some("Зьмест"), Some("укл."), Some("Рыс."), Some("Слоўнік тэрмінаў"), Some("Прадметны паказальнік"), None, Some("Сьпіс ілюстрацый"), Some("Сьпіс табліц"), Some("с."), Some("Частка"), Some("Прадмова"), Some("Доказ"), Some("Сьпіс літаратуры"), Some("гл."), Some("гл. таксама"), Some("Табліца"), Some("вх.")]),
    ("bg", [Some("Абстракт"), Some("Библиография"), Some("копия"), Some("Глава"), Some("Съдържание"), Some("Приложения"), Some("Фигура"), Some("Притурка"), Some("Азбучен указател"), None, Some("Списък на фигурите"), Some("Списък на таблиците"), Some("Стр."), Some("Част"), Some("Предговор"), Some("Доказателство"), Some("Литература"), Some("вж."), Some("вж. също и"), Some("Таблица"), Some("За")]),
    ("bn", [Some("সারসংক্ষেপ"), Some("তথ্যবিবরণ"), Some("অনুলিপি"), Some("অধ্যায়"), Some("সূচীপত্র"), Some("সংযুক্তি"), Some("ছবি/নকশা"), Some("পরিভাষার শব্দসম্ভার"), Some("সূচক/নির্দেশক"), None, Some("ছবি/নকশা সমূহের তালিকা"), Some("তালিকাসারণী"), Some("পৃষ্ঠা"), Some("খন্ড"), Some("পূর্বকথা"), Some("প্রমাণ"), Some("তথ্যসুত্রসমূহ"), Some("দেখুন"), Some("আরও দেখুন"), Some("সারনী"), Some("প্রতি")]),
    ("bo", [Some("གནད་བསྡུས།"), Some("དཔེ་ཆའི་ཐོ་གཞུང་།"), Some("འདྲ་བཤུས་ལེན་མཁན་"), Some("ལེའུ་"), Some("དཀར་ཆག།"), None, Some("པར་རིས་"), Some("མིང་ཚིག་རེའུ་མིག།"), Some("གསུལ་བྱང་།"), None, None, None, Some("ཤོག་"), Some("ཆ་ཤས་"), Some("དཔེ་དེབ་ཀྱི་གླེང་བརྗོད།"), Some("བདེན་དཔང་།"), None, None, None, Some("རེའུ་མིག་"), None]),
    ("br", [Some("Dvierrañ"), Some("Lennadurezh"), Some("Eilskrid da"), Some("Pennad"), Some("Taolenn"), Some("Dielloù kevret"), Some("Figurenn"), Some("Glossary"), Some("Meneger"), None, Some("Listenn ar Figurennoù"), Some("Listenn an taolennoù"), Some("Pajenn"), Some("Lodenn"), Some("Rakskrid"), Some("Proof"), Some("Daveennoù"), Some("Gwelout"), Some("Gwelout ivez"), Some("Taolenn"), Some("evit")]),
    ("bs", [Some("Sažetak"), Some("Bibliografija"), Some("Kopija"), Some("Poglavlje"), Some("Sadržaj"), Some("Prilozi"), Some("Slika"), Some("Rječnik"), Some("Indeks"), None, Some("Popis slika"), Some("Popis tabela"), Some("Stranica"), Some("Dio"), Some("Predgovor"), Some("Dokaz"), Some("Literatura"), Some("Vidjeti"), Some("Također vidjeti"), Some("Tabela"), Some("Prima")]),
    ("ca", [Some("Resum"), Some("Bibliografia"), Some("Còpies a"), Some("Capítol"), Some("Índex"), Some("Adjunt"), Some("Figura"), Some("Glossari"), Some("Índex alfabètic"), None, Some("Índex de figures"), Some("Índex de taules"), Some("Pàgina"), Some("Part"), Some("Pròleg"), Some("Demostració"), Some("Referències"), Some("Vegeu"), Some("Vegeu també"), Some("Taula"), Some("A")]),
    ("cs", [Some("Abstrakt"), Some("Literatura"), Some("Na vědomí"), Some("Kapitola"), Some("Obsah"), Some("Příloha"), Some("Obrázek"), Some("Slovník"), Some("Rejstřík"), None, Some("Seznam obrázků"), Some("Seznam tabulek"), Some("Strana"), Some("Část"), Some("Předmluva"), Some("Důkaz"), Some("Reference"), Some("viz"), Some("viz také"), Some("Tabulka"), Some("Komu")]),
    ("cu", [Some("Аннотация"), Some("Литература"), Some("исх."), Some("Глава"), Some("Содержание"), Some("вкл."), Some("Рис."), Some("Словарь терминов"), Some("Предметный указатель"), None, Some("Список иллюстраций"), Some("Список таблиц"), Some("с."), Some("Часть"), Some("Предисловие"), Some("Доказательство"), Some("Список литературы"), Some("см."), Some("см. также"), Some("Таблица"), Some("вх.")]),
    ("cy", [Some("Crynodeb"), Some("Llyfryddiaeth"), Some("copïau"), Some("Pennod"), Some("Cynnwys"), Some("amgaeëdig"), Some("Darlun"), Some("Rhestr termau"), Some("Mynegai"), None, Some("Rhestr Ddarluniau"), Some("Rhestr Dablau"), Some("tudalen"), Some("Rhan"), Some("Rhagair"), Some("Prawf"), Some("Cyfeiriadau"), Some("gweler"), Some("gweler hefyd"), Some("Taflen"), Some("At")]),
    ("cz", [Some("Abstrakt"), Some("Literatura"), Some("Na vědomí"), Some("Kapitola"), Some("Obsah"), Some("Příloha"), Some("Obrázek"), Some("Slovník"), Some("Index"), None, Some("Seznam obrázků"), Some("Seznam tabulek"), Some("Strana"), Some("Část"), Some("Předmluva"), Some("Důkaz"), Some("Reference"), Some("viz"), Some("viz"), Some("Tabulka"), Some("Komu")]),
    ("da", [Some("Resumé"), Some("Litteratur"), Some("Kopi til"), Some("Kapitel"), Some("Indhold"), Some("Vedlagt"), Some("Figur"), Some("Gloseliste"), Some("Indeks"), None, Some("Figurer"), Some("Tabeller"), Some("Side"), Some("Del"), Some("Forord"), Some("Bevis"), Some("Litteratur"), Some("Se"), Some("Se også"), Some("Tabel"), Some("Til")]),
    ("de", [Some("Zusammenfassung"), Some("Literaturverzeichnis"), Some("Verteiler"), Some("Kapitel"), Some("Inhaltsverzeichnis"), Some("Anlage(n)"), Some("Abbildung"), Some("Glossar"), Some("Index"), Some("Auflistung"), Some("Abbildungsverzeichnis"), Some("Tabellenverzeichnis"), Some("Seite"), Some("Teil"), Some("Vorwort"), Some("Beweis"), Some("Literatur"), Some("siehe"), Some("siehe auch"), Some("Tabelle"), Some("An")]),
    ("dsb", [Some("Abstrakt"), Some("Literatura"), Some("CC"), Some("Kapitl"), Some("Wopśimjeśe"), Some("Pśiłoga"), Some("Wobraz"), Some("Glossary"), Some("Indeks"), None, Some("Zapis wobrazow"), Some("Zapis tabulkow"), Some("Strona"), Some("Źěl"), Some("Zawod"), Some("Proof"), Some("Referency"), Some("gl."), Some("gl.\u{A0}teke"), Some("Tabulka"), Some("Komu")]),
    ("el", [Some("Περίληψη"), Some("Βιβλιογραφία"), Some("Κοινοποίηση"), Some("Κεφάλαιο"), Some("Περιεχόμενα"), Some("Συνημμένα"), Some("Σχήμα"), Some("Γλωσσάρι"), Some("Ευρετήριο"), None, Some("Κατάλογος Σχημάτων"), Some("Κατάλογος Πινάκων"), Some("Σελίδα"), Some("Μέρος"), Some("Πρόλογος"), Some("Απόδειξη"), Some("Αναφορές"), Some("βλέπε"), Some("βλέπε επίσης"), Some("Πίνακας"), Some("Προς")]),
    ("en", [Some("Abstract"), Some("Bibliography"), Some("cc"), Some("Chapter"), Some("Contents"), Some("encl"), Some("Figure"), Some("Glossary"), Some("Index"), Some("Listing"), Some("List of Figures"), Some("List of Tables"), Some("page"), Some("Part"), Some("Preface"), Some("Proof"), Some("References"), Some("see"), Some("see also"), Some("Table"), Some("To")]),
    ("eo", [Some("Resumo"), Some("Bibliografio"), Some("Kopie al"), Some("Ĉapitro"), Some("Enhavo"), Some("Aldono(j)"), Some("Figuro"), Some("Glosaro"), Some("Indekso"), None, Some("Listo de figuroj"), Some("Listo de tabeloj"), Some("Paĝo"), Some("Parto"), Some("Antaŭparolo"), Some("Pruvo"), Some("Citaĵoj"), Some("vidu"), Some("vidu ankaŭ"), Some("Tabelo"), Some("Al")]),
    ("es", [Some("Resumen"), Some("Bibliografía"), Some("Copia a"), Some("Capítulo"), Some("Índice"), Some("Adjunto"), Some("Figura"), Some("Glosario"), Some("Índice alfabético"), None, Some("Índice de figuras"), Some("Índice de cuadros"), Some("página"), Some("Parte"), Some("Prefacio"), Some("Demostración"), Some("Referencias"), Some("véase"), Some("véase también"), Some("Cuadro"), Some("A")]),
    ("es-ES", [Some("Resumen"), Some("Bibliografía"), Some("Copia a"), Some("Capítulo"), Some("Índice general"), Some("Adjunto(s)"), Some("Figura"), Some("Glosario"), Some("Índice alfabético"), None, Some("Índice de figuras"), Some("Índice de cuadros"), Some("Página"), Some("Parte"), Some("Prefacio"), Some("Prueba"), Some("Referencias"), Some("véase"), Some("véase también"), Some("Cuadro"), Some("A")]),
    ("es-MX", [Some("Resumen"), Some("Bibliografía"), Some("Copia a"), Some("Capítulo"), Some("Índice"), Some("Anexo"), Some("Figura"), Some("Glosario"), Some("Índice Alfabético"), None, Some("Índice de Figuras"), Some("Índice de Cuadros"), Some("Página"), Some("Parte"), Some("Prefacio"), Some("Demostración"), Some("Referencias"), Some("véase"), Some("véase también"), Some("Cuadro"), Some("A")]),
    ("et", [Some("Kokkuvõte"), Some("Kirjandus"), Some("Koopia(d)"), Some("Peatükk"), Some("Sisukord"), Some("Lisa(d)"), Some("Joonis"), Some("Sõnastik"), Some("Indeks"), Some("Kood"), Some("Joonised"), Some("Tabelid"), Some("Lk."), Some("Osa"), Some("Sissejuhatus"), Some("Korrektuur"), Some("Viited"), Some("vt."), Some("vt. ka"), Some("Tabel"), Some("Saaja")]),
    ("eu", [Some("Laburpena"), Some("Bibliografia"), Some("Kopia"), Some("Kapitulua"), Some("Gaien Aurkibidea"), Some("Erantsia"), Some("Irudia"), Some("Glosarioa"), Some("Kontzeptuen Aurkibidea"), None, Some("Irudien Zerrenda"), Some("Taulen Zerrenda"), Some("Orria"), Some("Atala"), Some("Hitzaurrea"), Some("Frogapena"), Some("Erreferentziak"), Some("Ikusi"), Some("Ikusi, halaber"), Some("Taula"), Some("Nori")]),
    ("fa", [Some("چکیده"), Some("کتاب‌نامه"), Some("رونوشت"), Some("فصل"), Some("فهرست"), Some("پیوست"), Some("شكل"), Some("فرهنگ‌نامه"), Some("نمایه"), None, Some("فهرست شکل‌ها"), Some("فهرست جدول‌ها"), Some("صفحه"), Some("بخش"), Some("پیش‌گفتار"), Some("اثبات"), Some("مرجع‌ها"), Some("ببینید"), Some("نیز ببینید"), Some("جدول"), Some("به")]),
    ("fi", [Some("Tiivistelmä"), Some("Kirjallisuutta"), Some("Jakelu"), Some("Luku"), Some("Sisällys"), Some("Liitteet"), Some("Kuva"), Some("Sanasto"), Some("Hakemisto"), None, Some("Kuvat"), Some("Taulukot"), Some("Sivu"), Some("Osa"), Some("Esipuhe"), Some("Todistus"), Some("Viitteet"), Some("katso"), Some("katso myös"), Some("Taulukko"), Some("Vastaanottaja")]),
    ("fil", [Some("Abstrak"), Some("Talaaklatan"), None, Some("Kabanata"), Some("Talalamanan"), None, Some("Laraw"), Some("Glosaryo"), Some("Talatuntunan"), None, Some("Talalarawan"), Some("Talatalayan"), Some("Pahina"), Some("Bahagi"), Some("Paunang Salita"), Some("Patunay"), Some("Talasanggunian"), Some("tignan ang"), Some("tignan din"), Some("Talay"), None]),
    ("fr", [Some("Résumé"), Some("Bibliographie"), Some("Cc"), Some("Chapitre"), Some("Table des matières"), None, Some("Figure"), Some("Glossaire"), Some("Index"), None, Some("Table des figures"), Some("Liste des tableaux"), Some("Page"), Some("Partie"), Some("Préface"), Some("Démonstration"), Some("Références"), Some("Voir"), Some("Voir aussi"), Some("Tableau"), Some("À")]),
    ("fur", [Some("Somari"), Some("Bibliografie"), Some("Cun copie a"), Some("Cjapitul"), Some("Tabele gjenerâl"), Some("Zonte(is)"), Some("Figure"), Some("Glossari"), Some("Tabele analitiche"), None, Some("Liste des figuris"), Some("Liste des tabelis"), Some("Pagjine"), Some("Part"), Some("Prefazion"), Some("Dimostrazion"), Some("Riferiments"), Some("cjale"), Some("cjale ancje"), Some("Tabele"), Some("Par")]),
    ("ga", [Some("Achoimre"), Some("Leabharliosta"), Some("cc"), Some("Caibidil"), Some("Clár Ábhair"), Some("faoi iamh"), Some("Léaráid"), Some("Glossary"), Some("Innéacs"), None, Some("Léaráidí"), Some("Táblaí"), Some("Leathanach"), Some("Cuid"), Some("Réamhrá"), Some("Cruthúnas"), Some("Tagairtí"), Some("féach"), Some("féach freisin"), Some("Tábla"), Some("Go")]),
    ("gd", [Some("Brìgh"), Some("Leabhraichean"), Some("lethbhreac gu"), Some("Caibideil"), Some("Clàr-obrach"), Some("a-staigh"), Some("Dealbh"), Some("Glossary"), Some("Clàr-innse"), None, Some("Liosta Dhealbh"), Some("Liosta Chlàr"), Some("t.d."), Some("Cuid"), Some("Preface"), Some("Proof"), Some("Iomraidh"), Some("see"), Some("see also"), Some("Clàr"), Some("gu")]),
    ("gl", [Some("Resumo"), Some("Bibliografía"), Some("Copia a"), Some("Capítulo"), Some("Índice"), Some("Adxunto"), Some("Figura"), Some("Glosario"), Some("Índice alfabético"), None, Some("Índice de figuras"), Some("Índice de cadros"), Some("Páxina"), Some("Parte"), Some("Prefacio"), Some("Demostración"), Some("Referencias"), Some("véxase"), Some("véxase tamén"), Some("Cadro"), Some("A")]),
    ("grc", [Some("Περίληψις"), Some("Βιβλιογραφία"), Some("Κοινοποίησις"), Some("Κεφάλαιον"), Some("Περιεχόμενα"), Some("Συνημμένως"), Some("Σχῆμα"), Some("Γλωσσάριον"), Some("Εὑρετήριον"), None, Some("Κατάλογος σχημάτων"), Some("Κατάλογος πινάκων"), Some("Σελὶς"), Some("Μέρος"), Some("Προοίμιον"), Some("Ἀπόδειξις"), Some("Ἀναφοραὶ"), Some("ὃρα"), Some("ὃρα ὡσαύτως"), Some("Πίναξ"), Some("Πρὸς")]),
    ("gu", [None, None, None, Some("પ્રકરણ"), None, None, None, None, Some("અનુક્રમણિકા"), None, None, None, Some("પાનુ"), Some("ભાગ"), None, Some("પુરાવો"), None, Some("જુવો"), Some("ઉપરાંત"), Some("ટેબલ"), None]),
    ("ha", [Some("Taƙaitawa"), Some("Fahirinsa"), Some("cc"), Some("Babi"), Some("Abin da ke ciki"), Some("saƙe"), Some("Addadi"), Some("Ƙamus"), Some("Fihirinsa"), None, Some("Tsarin Addadi"), Some("Tsarin tabili"), Some("Shafi"), Some("Kashi"), Some("Gabatarwa"), Some("Shaida"), Some("Nassoshi"), Some("duba"), Some("kuma"), Some("tabili"), Some("je")]),
    ("he", [Some("תקציר"), Some("ביבליוגרפיה"), Some("העתקים"), Some("פרק"), Some("תוכן העניינים"), Some("רצ\"ב"), Some("איור"), Some("מילון מונחים"), Some("מפתח"), None, Some("רשימת האיורים"), Some("רשימת הטבלאות"), Some("עמוד"), Some("חלק"), Some("מבוא"), Some("הוכחה"), Some("מקורות"), Some("ראה"), Some("ראה גם"), Some("טבלה"), Some("אל")]),
    ("hi", [Some("सारांश"), Some("संदर्भ-ग्रन्थ"), None, Some("अध्याय"), Some("अनुक्रम"), None, Some("चित्र"), Some("शब्दार्थ सूची"), Some("सूची"), None, Some("चित्रों की सूची"), Some("तालिकाओं की सूची"), Some("पृष्ठ"), Some("खण्ड"), Some("प्रस्तावना"), Some("प्रमाण"), Some("हवाले"), Some("देखिए"), Some("और देखिए"), Some("तालिका"), None]),
    ("hr", [Some("Sažetak"), Some("Bibliografija"), Some("Kopija"), Some("Poglavlje"), Some("Sadržaj"), Some("Prilozi"), Some("Slika"), Some("Pojmovnik"), Some("Kazalo"), None, Some("Popis slika"), Some("Popis tablica"), Some("Stranica"), Some("Dio"), Some("Predgovor"), Some("Dokaz"), Some("Literatura"), Some("Vidjeti"), Some("Također vidjeti"), Some("Tablica"), Some("Prima")]),
    ("hsb", [Some("Abstrakt"), Some("Literatura"), Some("CC"), Some("Kapitl"), Some("Wobsah"), Some("Přłoha"), Some("Wobraz"), Some("Glossary"), Some("Indeks"), None, Some("Zapis wobrazow"), Some("Zapis tabulkow"), Some("Strona"), Some("Dźěl"), Some("Zawod"), Some("Proof"), Some("Referency"), Some("hl."), Some("hl.\u{A0}tež"), Some("Tabulka"), Some("Komu")]),
    ("hu", [Some("Kivonat"), Some("Irodalomjegyzék"), Some("Körlevél–címzettek"), Some("fejezet"), Some("Tartalomjegyzék"), Some("Melléklet"), Some("ábra"), Some("Szójegyzék"), Some("Tárgymutató"), None, Some("Ábrák jegyzéke"), Some("Táblázatok jegyzéke"), Some("oldal"), Some("rész"), Some("Előszó"), Some("Bizonyítás"), Some("Hivatkozások"), Some("lásd"), Some("lásd még"), Some("táblázat"), Some("Címzett")]),
    ("hy", [Some("Սեղմագիր"), Some("Գրականություն"), Some("Կրկնօրինակը՝"), Some("Գլուխ"), Some("Բովանդակություն"), Some("Կից՝"), Some("Նկար"), Some("Տերմինների ցանկ"), Some("Առարկայական ցանկ"), None, Some("Նկարների ցանկ"), Some("Աղյուսակների ցանկ"), Some("էջ"), Some("Մաս"), Some("Նախաբան"), Some("Ապացույց"), Some("Հղումներ"), Some("տե՛ս"), Some("տե՛ս նաև"), Some("Աղյուսակ"), None]),
    ("ia", [Some("Summario"), Some("Bibliographia"), Some("Copia"), Some("Capitulo"), Some("Contento"), Some("Incluso"), Some("Figura"), Some("Glossario"), Some("Indice"), None, Some("Lista de figuras"), Some("Lista de tabellas"), Some("Pagina"), Some("Parte"), Some("Prefacio"), Some("Prova"), Some("Referentias"), Some("vide"), Some("vide etiam"), Some("Tabella"), Some("A")]),
    ("id", [Some("Ringkasan"), Some("Bibliografi"), Some("cc"), Some("Bab"), Some("Daftar Isi"), Some("Lampiran"), Some("Gambar"), Some("Daftar Istilah"), Some("Indeks"), None, Some("Daftar Gambar"), Some("Daftar Tabel"), Some("Halaman"), Some("Bagian"), Some("Pendahuluan"), Some("Bukti"), Some("Pustaka"), Some("lihat"), Some("lihat juga"), Some("Tabel"), Some("Kepada")]),
    ("is", [Some("Útdráttur"), Some("Heimildir"), Some("Samrit"), Some("Kafli"), Some("Efnisyfirlit"), Some("Hjálagt"), Some("Mynd"), Some("Orðalisti"), Some("Atriðisorðaskrá"), None, Some("Myndaskrá"), Some("Töfluskrá"), Some("Blaðsíða"), Some("Hluti"), Some("Formáli"), Some("Sönnun"), Some("Heimildir"), Some("Sjá"), Some("Sjá einnig"), Some("Tafla"), Some("Til")]),
    ("it", [Some("Sommario"), Some("Bibliografia"), Some("e\u{A0}p.\u{A0}c."), Some("Capitolo"), Some("Indice"), Some("Allegati"), Some("Figura"), Some("Glossario"), Some("Indice analitico"), None, Some("Elenco delle figure"), Some("Elenco delle tabelle"), Some("Pag."), Some("Parte"), Some("Prefazione"), Some("Dimostrazione"), Some("Riferimenti bibliografici"), Some("vedi"), Some("vedi anche"), Some("Tabella"), Some("Per")]),
    ("ja", [Some("概要"), Some("文献目録"), Some("同報"), Some("章"), Some("目次"), Some("添付"), Some("図"), Some("用語集"), Some("索引"), None, Some("図目次"), Some("表目次"), Some("頁"), Some("部"), Some("端書き"), Some("証明"), Some("参考文献"), Some("参照"), Some("参照"), Some("表"), Some("宛先")]),
    ("ka", [Some("ანოტაცია"), Some("ლიტერატურა"), Some("წყარ."), Some("თავი"), Some("შინაარსი"), Some("ჩათვ."), Some("სურ."), Some("ტერმინები"), Some("საძიებელი"), None, Some("სურათი"), Some("ცხრილი"), Some("გვ."), Some("ნაწილი"), Some("წინასიტყვაობა"), Some("დამტკიცება"), Some("ლიტერატურა"), Some("იხ."), Some("იხ. ასევე"), Some("ცხრ."), Some("შ.")]),
    ("km", [Some("សង្ខេប"), Some("គន្ថនិទ្ទេស"), Some("ចម្លងជួន"), Some("ជំពូក"), Some("មាតិការ"), Some("ឯកសារភ្ជាប់"), Some("រូប"), Some("សទានុក្រម"), Some("សន្ទស្សន៍"), None, Some("បញ្ជីរូបភាព"), Some("បញ្ជីតារាង"), Some("ទំព័រ"), Some("ផ្នែក"), Some("អារម្ភកថា"), Some("សម្រាយ"), Some("ឯកសារយោង"), Some("មើល"), Some("មើលបន្ថែម"), Some("តារាង"), Some("ផ្ញើរទៅ")]),
    ("kn", [Some("ಸಾರಾಂಶ"), Some("ಗ್ರಂಥಸೂಚಿ"), Some("cc"), Some("ಅಧ್ಯಾಯ"), Some("ವಿಷಯಗಳು"), Some("encl"), Some("ಚಿತ್ರ"), None, Some("ಸೂಚಿ"), None, Some("ಚಿತ್ರಗಳ ಪಟ್ಟಿ"), Some("ಕೋಷ್ಟಕಗಳ ಪಟ್ಟಿ"), Some("ಪುಟ"), Some("ಭಾಗ"), Some("ಮುನ್ನುಡಿ"), Some("ಕರಡುಪ್ರತಿ"), Some("ಉಲ್ಲೇಖಗಳು"), Some("ನೋಡು"), Some("ಇದನ್ನೂ ಸಹ ನೋಡು"), Some("ಕೋಷ್ಟಕ"), Some("ಗೆ")]),
    ("ko", [Some("요약"), Some("참고문헌"), Some("사본"), Some("장"), Some("차례"), Some("동봉"), Some("그림"), None, Some("찾아보기"), None, Some("그림 차례"), Some("표 차례"), Some("페이지"), None, Some("서문"), Some("증명"), Some("참고문헌"), None, None, Some("표"), Some("수신")]),
    ("la", [Some("Summarium"), Some("Conspectus librorum"), Some("Exemplar"), Some("Caput"), Some("Index"), Some("Additur"), Some("Descriptio"), Some("Glossarium"), Some("Index rerum notabilium"), None, Some("Conspectus descriptionum"), Some("Conspectus tabularum"), Some("charta"), Some("Pars"), Some("Praefatio"), Some("Demonstratio"), Some("Conspectus librorum"), Some("cfr."), Some("cfr."), Some("Tabula"), None]),
    ("lb", [Some("Resümee"), Some("Bibliographie"), Some("Distributeur"), Some("Kapitel"), Some("Contenue"), Some("Annex(en)"), Some("Bild"), Some("Glossär"), Some("Index"), None, Some("Lëscht vun de Biller"), Some("Lëscht vun den Tabellen"), Some("Säit"), Some("Deel"), Some("Virwuert"), Some("Beweis"), Some("Literatur"), Some("kuck"), Some("kuck och"), Some("Tabell"), Some("Un")]),
    ("lo", [Some("ບົດຫຍໍ້ຄວາມ"), Some("ເອກະສານອ້າງອີງ"), Some("ສໍາເນົາເຖິງ"), Some("ບົດທີ"), Some("ສາລະບານ"), Some("ເອກະສານປະກອບ"), Some("ຮູບທີ"), Some("ປະມວນສັບ"), Some("ດັດຊະນີ"), None, Some("ສາລະບານຮູບ"), Some("ສາລະບານຕາຕະລາງ"), Some("ໜ້າ"), Some("ພາກ"), Some("ຄໍານໍາ"), Some("ຂໍ້ພິສູດ"), Some("ໜັງສືອ້າງອີງ"), Some("ອ່ານ"), Some("ອ່ານເພີ່ມ"), Some("ຕາຕະລາງທີ"), Some("ຮຽນ")]),
    ("lt", [Some("Santrauka"), Some("Literatūra"), Some("Kopijos"), Some("Skyrius"), Some("Turinys"), Some("Įdėta"), Some("pav."), Some("Terminų žodynas"), Some("Rodyklė"), None, Some("Iliustracijų sąrašas"), Some("Lentelių sąrašas"), Some("puslapis"), Some("Dalis"), Some("Pratarmė"), Some("Įrodymas"), Some("Literatūra"), Some("žiūrėk"), Some("taip pat"), Some("lentelė"), Some("Kam")]),
    ("lv", [Some("Anotācija"), Some("Literatūra"), Some("Kopija(s)"), Some("Nodaļa"), Some("Saturs"), Some("Pielikumā"), Some("Att."), None, Some("Priekšmetu rādītājs"), None, Some("Attēlu saraksts"), Some("Tabulu saraksts"), Some("lpp."), Some("Daļa"), Some("Priekšvārds"), Some("Pierādījums"), Some("Literatūras saraksts"), Some("sk."), Some("sk. arī"), Some("Tabula"), Some("To")]),
    ("mk", [Some("Апстракт"), Some("Библиографиjа"), Some("копиjа"), Some("Глава"), Some("Содржина"), Some("Прилози"), Some("Слика"), Some("Речник"), Some("Индекс на термини"), None, Some("Листа на слики"), Some("Листа на табели"), Some("стр."), Some("Дел"), Some("Предговор"), Some("доказ"), Some("Литература"), Some("види"), Some("види исто така"), Some("Табела"), Some("За")]),
    ("ml", [Some("സാരാംശം"), None, None, Some("അദ്ധ്യായം"), Some("ഉള്ളടക്കം"), None, Some("ചിത്രം"), None, Some("സൂചിക"), None, Some("ചിത്രസൂചിക"), Some("പട്ടികകളുടെ സൂചിക"), None, Some("ഭാഗം"), None, None, None, Some("കാണുക"), Some("ഇതും കാണുക"), Some("പട്ടിക"), None]),
    ("mn", [Some("Удиртгал"), Some("Номзүй"), Some("э.с."), Some("Бүлэг"), Some("Гарчиг"), Some("Ишлэл"), Some("Зураг"), None, Some("Товъёг"), None, Some("Зургийн жагсаалт"), Some("Хүснэгтийн жагсаалт"), Some("тал"), Some("Хэсэг"), Some("Өмнөх үг"), Some("Баталгаа"), Some("Ашигласан ном"), Some("талд үз"), Some("мөн талд үз"), Some("Хүснэгт"), None]),
    ("mr", [Some("सारांश"), Some("संदर्भसूची"), Some("प्रत"), Some("प्रकरण"), Some("अनुक्रमणिका"), Some("समाविष्ट"), Some("आकृती"), Some("संज्ञासूची"), Some("सूची"), None, Some("आकृत्यांची सूची"), Some("कोष्टकसूची"), Some("पृष्ठ"), Some("खंड"), Some("प्रस्तावना"), Some("सिद्धता"), Some("संदर्भ"), Some("पाहा"), Some("हेदेखील पाहा"), Some("कोष्टक"), Some("प्रति")]),
    ("ms", [Some("Abstrak"), Some("Bibliografi"), Some("sk"), Some("Bab"), Some("Kandungan"), Some("Lampiran"), Some("Gambar"), Some("Istilah"), Some("Indeks"), None, Some("Senarai Gambar"), Some("Senarai Jadual"), Some("Halaman"), Some("Bahagian"), Some("Prakata"), Some("Bukti"), Some("Rujukan"), Some("sila rujuk"), Some("rujuk juga"), Some("Jadual"), Some("Kepada")]),
    ("nb", [Some("Sammendrag"), Some("Bibliografi"), Some("Kopi sendt"), Some("Kapittel"), Some("Innhold"), Some("Vedlegg"), Some("Figur"), Some("Ordliste"), Some("Register"), None, Some("Figurer"), Some("Tabeller"), Some("Side"), Some("Del"), Some("Forord"), Some("Bevis"), Some("Referanser"), Some("Se"), Some("Se også"), Some("Tabell"), Some("Til")]),
    ("nl", [Some("Samenvatting"), Some("Bibliografie"), Some("cc"), Some("Hoofdstuk"), Some("Inhoudsopgave"), Some("Bĳlage(n)"), Some("Figuur"), Some("Verklarende Woordenlĳst"), Some("Index"), None, Some("Lĳst van figuren"), Some("Lĳst van tabellen"), Some("Pagina"), Some("Deel"), Some("Voorwoord"), Some("Bewĳs"), Some("Referenties"), Some("zie"), Some("zie ook"), Some("Tabel"), Some("Aan")]),
    ("nn", [Some("Samandrag"), Some("Litteratur"), Some("Kopi til"), Some("Kapittel"), Some("Innhald"), Some("Vedlegg"), Some("Figur"), Some("Ordliste"), Some("Register"), None, Some("Figurar"), Some("Tabellar"), Some("Side"), Some("Del"), Some("Forord"), Some("Bevis"), Some("Referansar"), Some("Sjå"), Some("Sjå òg"), Some("Tabell"), Some("Til")]),
    ("no", [Some("Sammendrag"), Some("Bibliografi"), Some("Kopi sendt"), Some("Kapittel"), Some("Innhold"), Some("Vedlegg"), Some("Figur"), Some("Ordliste"), Some("Register"), None, Some("Figurer"), Some("Tabeller"), Some("Side"), Some("Del"), Some("Forord"), Some("Bevis"), Some("Referanser"), Some("Se"), Some("Se også"), Some("Tabell"), Some("Til")]),
    ("oc", [Some("Resumit"), Some("Bibliografia"), Some("còpia a"), Some("Capítol"), Some("Ensenhador"), Some("Pèça junta"), Some("Figura"), Some("Glossari"), Some("Indèx"), None, Some("Taula de las figuras"), Some("Taula dels tablèus"), Some("Pagina"), Some("Partida"), Some("Prefàcia"), Some("Demostracion"), Some("Referéncias"), Some("vejatz"), Some("vejatz tanben"), Some("Tablèu"), Some("A")]),
    ("or", [Some("ସାରାଂଶ"), Some("ସୂଚନା"), Some("କପି କରନ୍ତୁ"), Some("ଅଧ୍ୟାୟ"), Some("ସୁଚୀ ପତ୍ର"), Some("ସଂଲଗ୍ନ"), Some("ପ୍ରତିଛବି"), Some("ଶବ୍ଦର ଶବ୍ଦକୋଷ"), Some("ସୂଚକାଙ୍କ"), None, Some("ପ୍ରତିଛବି ତାଲିକା"), Some("ଟେବୁଲ ତାଲିକା"), Some("ପୃଷ୍ଠା"), Some("ବିଭାଗ"), Some("ପ୍ରାରମ୍ଭ"), Some("ପ୍ରମାଣ"), Some("ସନ୍ଦର୍ଭ"), Some("ଦେଖନ୍ତୁ"), Some("ଅଧିକ ଦେଖନ୍ତୁ"), Some("ଟେବୁଲ୍"), Some("ପ୍ରତି")]),
    ("pa", [Some("ਨਿਚੋੜ"), Some("ਸੰਬੰਧਤ ਹਵਾਲੇ"), Some("ਕਾਪੀ"), Some("ਪਾਠ"), Some("ਸਮਗਰੀ"), Some("ਨੱਥੀ"), Some("ਸ਼ਕਲ"), Some("ਕੁੰਜੀ"), Some("ਸੂਚੀ"), None, Some("ਸ਼ਕਲਾਂ ਦੀ ਲੜੀ"), Some("ਲੜੀਆਂ ਦਾ ਲੇਖਾ"), Some("ਵਰਕਾ"), Some("ਹਿੱਸਾ"), Some("ਮੁੱਖਬੰਦ"), Some("ਪਰਮਾਣ"), Some("ਹਵਾਲਾ"), Some("ਵੇਖੋ"), Some("ਹੋਰ"), Some("ਲੇਖਾ"), None]),
    ("pl", [Some("Streszczenie"), Some("Bibliografia"), Some("Kopie"), Some("Rozdział"), Some("Spis treści"), Some("Załącznik"), Some("Rysunek"), Some("Glossary"), Some("Indeks"), None, Some("Spis rysunków"), Some("Spis tabel"), Some("Strona"), Some("Część"), Some("Przedmowa"), Some("Dowód"), Some("Literatura"), Some("Zobacz"), Some("Zobacz też"), Some("Tabela"), Some("Do")]),
    ("pms", [Some("Somari"), Some("Bibliografìa"), Some("Con còpia a"), Some("Capìtol"), Some("Tàula"), Some("Gionta/e"), Some("Figura"), Some("Glossari"), Some("Tàula analìtica"), None, Some("Lista dle figure"), Some("Lista dle tabele"), Some("Pàgina"), Some("Part"), Some("Prefassion"), Some("Dimostrassion"), Some("Riferiment"), Some("vëd"), Some("vëd anche"), Some("Tabela"), Some("Për")]),
    ("pt", [Some("Resumo"), Some("Bibliografia"), Some("Com cópia a"), Some("Capítulo"), Some("Conteúdo"), Some("Anexo"), Some("Figura"), Some("Glossário"), Some("Índice"), None, Some("Lista de Figuras"), Some("Lista de Tabelas"), Some("Página"), Some("Parte"), Some("Prefácio"), Some("Demonstração"), Some("Referências"), Some("ver"), Some("ver também"), Some("Tabela"), Some("Para")]),
    ("pt-BR", [Some("Resumo"), Some("Referências Bibliográficas"), Some("Cópia para"), Some("Capítulo"), Some("Sumário"), Some("Anexo"), Some("Figura"), Some("Glossário"), Some("Índice Remissivo"), None, Some("Lista de Figuras"), Some("Lista de Tabelas"), Some("Página"), Some("Parte"), Some("Prefácio"), Some("Demonstração"), Some("Referências"), Some("veja"), Some("veja também"), Some("Tabela"), Some("Para")]),
    ("rm", [Some("Recapitulaziun"), Some("Index bibliografic"), Some("Copia a"), Some("Chapitel"), Some("Tavla dal cuntegn"), Some("Agiunta(s)"), Some("Figura"), Some("Glossari"), Some("Register da materias"), None, Some("Tavla da las figuras"), Some("Tavla da las tabellas"), Some("pagina"), Some("Part"), Some("Prefaziun"), Some("Demonstraziun"), Some("Bibliografia"), Some("vesair"), Some("vesair era"), Some("Tabella"), Some("A")]),
    ("ro", [Some("Rezumat"), Some("Bibliografie"), Some("Copie"), Some("Capitolul"), Some("Cuprins"), Some("Anexă"), Some("Figura"), Some("Glosar"), Some("Glosar"), None, Some("Listă de figuri"), Some("Listă de tabele"), Some("Pagina"), Some("Partea"), Some("Prefaţă"), Some("Demonstraţie"), Some("Bibliografie"), Some("Vezi"), Some("Vezi de asemenea"), Some("Tabela"), Some("Pentru")]),
    ("ru", [Some("Аннотация"), Some("Литература"), Some("исх."), Some("Глава"), Some("Содержание"), Some("вкл."), Some("Рис."), Some("Словарь терминов"), Some("Предметный указатель"), None, Some("Список иллюстраций"), Some("Список таблиц"), Some("с."), Some("Часть"), Some("Предисловие"), Some("Доказательство"), Some("Список литературы"), Some("см."), Some("см. также"), Some("Таблица"), Some("вх.")]),
    ("se", [Some("Čoahkkáigeassu"), Some("Girjjálašvuohta"), Some("Kopia sáddejuvvon"), Some("Kapihttal"), Some("Sisdoallu"), Some("Mielddus"), Some("Govus"), Some("Sátnelistu"), Some("Registtar"), None, Some("Govvosat"), Some("Tabeallat"), Some("Siidu"), Some("Oassi"), Some("Ovdasátni"), Some("Duođaštus"), Some("Čujuhusat"), Some("geahča"), Some("geahča maiddái"), Some("Tabealla"), Some("Vuostáiváldi")]),
    ("si", [Some("සංක්ෂෙපය"), Some("ග්‍රන්ථ නාමාවලිය"), Some("පිටපත්"), Some("පරිච්ඡේදය"), Some("පටුන"), Some("ඇමුණුම"), Some("සටහන"), Some("පදමාලාව"), Some("සූචිය"), None, Some("සටහන් ලේඛනය"), Some("වගු ලේඛනය"), Some("පිට"), Some("කොටස"), Some("පෙරවදන"), Some("සාධනය"), Some("යොමුව"), Some("බලනු"), Some("තවද"), Some("වගුව"), Some("වෙත")]),
    ("sk", [Some("Abstrakt"), Some("Literatúra"), Some("cc."), Some("Kapitola"), Some("Obsah"), Some("Príloha"), Some("Obr."), Some("Slovník"), Some("Register"), None, Some("Zoznam obrázkov"), Some("Zoznam tabuliek"), Some("Str."), Some("Časť"), Some("Predhovor"), Some("Dôkaz"), Some("Literatúra"), Some("viď"), Some("viď tiež"), Some("Tabuľka"), Some("Pre")]),
    ("sl", [Some("Povzetek"), Some("Literatura"), Some("Kopije"), Some("Poglavje"), Some("Kazalo"), Some("Priloge"), Some("Slika"), Some("Slovar"), Some("Stvarno kazalo"), None, Some("Slike"), Some("Tabele"), Some("Stran"), Some("Del"), Some("Predgovor"), Some("Dokaz"), Some("Literatura"), Some("glej"), Some("glej tudi"), Some("Tabela"), Some("Prejme")]),
    ("sq", [Some("Përmbledhja"), Some("Bibliografia"), Some("Kopja"), Some("Kapitulli"), Some("Përmbajtja"), Some("Lidhja"), Some("Figura"), Some("Përhasja e Fjalëve"), Some("Indeksi"), None, Some("Figurat"), Some("Tabelat"), Some("Faqe"), Some("Pjesa"), Some("Parathenia"), Some("Vërtetim"), Some("Referencat"), Some("shiko"), Some("shiko dhe"), Some("Tabela"), Some("Për")]),
    ("sr", [Some("Сажетак"), Some("Библиографиjа"), Some("Копиjе"), Some("Глава"), Some("Садржаj"), Some("Прилози"), Some("Слика"), Some("Речник"), Some("Индекс"), None, Some("Списак слика"), Some("Списак табела"), Some("страна"), Some("Део"), Some("Предговор"), Some("Доказ"), Some("Литература"), Some("види"), Some("видитакође"), Some("Табела"), Some("Прима")]),
    ("sr-Latn", [Some("Sažetak"), Some("Bibliografija"), Some("Kopije"), Some("Glava"), Some("Sadržaj"), Some("Prilozi"), Some("Slika"), Some("Rečnik"), Some("Indeks"), None, Some("Spisak slika"), Some("Spisak tabela"), Some("strana"), Some("Deo"), Some("Predgovor"), Some("Dokaz"), Some("Literatura"), Some("vidi"), Some("vidi takođe"), Some("Tabela"), Some("Prima")]),
    ("sv", [Some("Sammanfattning"), Some("Litteraturförteckning"), Some("Kopia för kännedom"), Some("Kapitel"), Some("Innehåll"), Some("Bil."), Some("Figur"), Some("Ordlista"), Some("Sakregister"), None, Some("Figurer"), Some("Tabeller"), Some("Sida"), Some("Del"), Some("Förord"), Some("Bevis"), Some("Referenser"), Some("se"), Some("se även"), Some("Tabell"), Some("Till")]),
    ("ta", [Some("சாராம்சம்"), None, None, Some("அத்தியாயம்"), Some("உள்ளே"), None, Some("படம்"), None, Some("சுட்டி"), None, Some("படங்களின் பட்டியல்"), Some("அட்டவணை பட்டியல்"), None, Some("பகுதி"), None, None, None, Some("பார்க்க"), None, Some("அட்டவணை"), None]),
    ("te", [Some("సారాంశం"), Some("గ్రంథాల జాబితా"), Some("సిసి"), Some("అధ్యాయము"), Some("విషయాలు"), Some("ఎంక్లోజర్*"), Some("ఆకృతి"), Some("నిఘంటువు"), Some("విషయ సూచిక"), None, Some("ఆకృతుల జాబితా"), Some("పట్టికల జాబితా"), Some("పేజి"), Some("భాగం"), Some("ముందుమాట"), Some("రుజువు"), Some("ఆధారాలు"), Some("చూడండి"), Some("కూడా చూడండి"), Some("పట్టిక"), Some("కి")]),
    ("th", [Some("บทคัดย่อ"), Some("บรรณานุกรม"), Some("สำเนาถึง"), Some("บทที่"), Some("สารบัญ"), Some("สิ่งที่แนบมาด้วย"), Some("รูปที่"), None, Some("ดรรชนี"), None, Some("สารบัญรูป"), Some("สารบัญตาราง"), Some("หน้า"), Some("ภาค"), Some("บทนำ"), Some("พิสูจน์"), Some("หนังสืออ้างอิง"), Some("ดู"), Some("ดูเพิ่มเติม"), Some("ตารางที่"), Some("เรียน")]),
    ("tk", [Some("Gysgaça manysy"), Some("Çeşmeler"), Some("Iberilenler"), Some("Bap"), Some("Mazmuny"), Some("Goşmaça"), Some("Surat"), Some("Sözlük"), Some("Indeks"), None, Some("Suratlaryň sanawy"), Some("Tablisalaryň sanawy"), Some("Sahypa"), Some("Bölüm"), Some("Sözbaşy"), Some("Delil"), Some("Çeşmeler"), Some("ser."), Some("şuňa-da ser."), Some("Tablisa"), Some("Kime")]),
    ("tr", [Some("Özet"), Some("Kaynakça"), Some("Diğer Alıcılar"), Some("Bölüm"), Some("İçindekiler"), Some("İlişik"), Some("Şekil"), Some("Lügatçe"), Some("Dizin"), None, Some("Şekil Listesi"), Some("Tablo Listesi"), Some("Sayfa"), Some("Kısım"), Some("Önsöz"), Some("Kanıt"), Some("Kaynaklar"), Some("bkz."), Some("ayrıca bkz."), Some("Tablo"), Some("Alıcı")]),
    ("ua", [Some("Резюме"), Some("Бібліографія"), Some("Розповсюджувач"), Some("Розділ"), Some("Зміст"), Some("Додаток(и)"), Some("Ілюстрація"), Some("Глосарій"), Some("Індекс"), Some("Список"), Some("Список рисунків"), Some("Список таблиць"), Some("Сторінка"), Some("Частина"), Some("Передмова"), Some("Докази"), Some("Література"), Some("див."), Some("див. також"), Some("Таблиця"), Some("До")]),
    ("ug", [Some("ئابستراكت"), Some("پايدىلانما"), Some("باشقا تاپشۇرۇۋالغۇچى"), Some("باب"), Some("مۇندەرىجە"), Some("قوشۇمچە ھۆججەت"), Some("رەسىم"), Some("لۇغەت"), Some("ئىندېكىس"), None, Some("رەسىملەر"), Some("جەدۋەللەر"), Some("بەت"), Some("قىسىم"), Some("كىرىش سۆز"), Some("ئىسپات"), Some("پايدىلانما"), Some("قاراڭ"), Some("ئايرىم قاراڭ"), Some("جەدۋەل"), Some("تاپشۇرۇۋالغۇچى")]),
    ("uk", [Some("Анотація"), Some("Бібліоґрафія"), Some("копія"), Some("Розділ"), Some("Зміст"), Some("вкладка"), Some("Рис."), Some("Словник термінів"), Some("Покажчик"), None, Some("Перелік ілюстрацій"), Some("Перелік таблиць"), Some("с."), Some("Частина"), Some("Вступ"), Some("Доведення"), Some("Література"), Some("див."), Some("див. також"), Some("Табл."), Some("До")]),
    ("ur", [Some("ملخّص"), Some("کتابیات"), Some("نقل"), Some("باب"), Some("فہرست عنوانات"), Some("منسلک"), Some("شكل"), Some("لغت"), Some("اشاریہ"), None, Some("فہرست اشکال"), Some("فہرست جداول"), Some("صفحہ"), Some("حصّہ"), Some("دیباچہ"), Some("ثبوت"), Some("حوالہ جات"), Some("ملاحظہ ہو"), Some("ایضاً"), Some("جدول"), Some("بملاحظہ")]),
    ("vi", [Some("Tóm tắt nội dung"), Some("Tài liệu tham khảo"), Some("Cùng gửi"), Some("Chương"), Some("Mục lục"), Some("Kèm theo"), Some("Hình"), Some("Từ điển chú giải"), Some("Chỉ mục"), None, Some("Danh sách hình vẽ"), Some("Danh sách bảng"), Some("Trang"), Some("Phần"), Some("Lời nói đầu"), Some("Chứng minh"), Some("Tài liệu"), Some("Xem"), Some("Xem thêm"), Some("Bảng"), Some("Gửi")]),
    ("zh-Hans", [Some("摘要"), Some("文献目录"), Some("副本"), Some("章"), Some("目录"), Some("附件"), Some("图"), Some("术语"), Some("索引"), Some("列表"), Some("附图目录"), Some("表格索引"), Some("页"), Some("段"), Some("序"), Some("校对"), Some("参考文献"), Some("见"), Some("参见"), Some("表"), Some("到")]),
    ("zh-Hant", [Some("摘要"), Some("文獻目錄"), Some("副本"), Some("章"), Some("目錄"), Some("附件"), Some("圖"), Some("術語"), Some("索引"), Some("列表"), Some("附圖目錄"), Some("表格索引"), Some("頁"), Some("段"), Some("序"), Some("校對"), Some("參考文獻"), Some("見"), Some("參見"), Some("表"), Some("到")]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages() {
        assert_eq!(translate("de-AT", Term::Figure), Some("Abbildung"));
        assert_eq!(translate("pt_BR", Term::Contents), Some("Sum\u{e1}rio"));
        assert_eq!(translate("sr-Latn-RS", Term::Table), Some("Tabela"));
        assert_eq!(translate("zh-TW", Term::Table), None);
        assert!(TRANSLATIONS.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn missing_language() {
        let mut env = Env::default();
        assert_eq!(term(&mut env, Some("xx"), Term::Figure), "");
        assert_eq!(env.warnings[1], "The term Figure has no translation defined.");
    }
}
