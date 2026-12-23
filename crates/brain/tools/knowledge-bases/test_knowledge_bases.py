"""Checks knowledge_bases.py on small made-up files in each source's format. Run: python3 test_knowledge_bases.py"""
import json, os, subprocess, sys, tempfile, unittest, zipfile

HERE = os.path.dirname(os.path.abspath(__file__))

PROTEINS = """\
ID   CFTR_HUMAN              Reviewed;        1480 AA.
AC   P13569; Q20BG8;
DE   RecName: Full=Cystic fibrosis transmembrane conductance regulator {ECO:0000303|PubMed:2475911};
DE            Short=CFTR;
DE            EC=5.6.1.6 {ECO:0000269|PubMed:8910473};
DE   AltName: Full=Channel conductance-controlling ATPase;
DE   Contains:
DE     RecName: Full=Not the whole protein;
GN   Name=CFTR; Synonyms=ABCC7;
OX   NCBI_TaxID=9606;
CC   -!- FUNCTION: Epithelial ion channel that plays an important role in the
CC       regulation of epithelial ion- and water transport (PubMed:26823428,
CC       PubMed:9999). Mediates ATP-
CC       dependent transport. {ECO:0000269|PubMed:26823428}.
CC   -!- CATALYTIC ACTIVITY:
CC       Reaction=ATP + H2O = ADP + phosphate + H(+); Xref=Rhea:RHEA:13065,
CC         ChEBI:CHEBI:15377; Evidence={ECO:0000269|PubMed:8910473};
CC   -!- INTERACTION:
CC       P13569; P08107: HSPA1B; NbExp=7; IntAct=EBI-349854, EBI-11052499;
CC       P13569; O14745: NHERF1; NbExp=11; IntAct=EBI-349854, EBI-349787;
CC       P13569; Q00000: ONCE; NbExp=1; IntAct=EBI-1, EBI-2;
CC   -!- SUBCELLULAR LOCATION: Apical cell membrane {ECO:0000250|UniProtKB:P1};
CC       Multi-pass membrane protein {ECO:0000255}. Note=The channel moves.
CC   -!- DISEASE: Cystic fibrosis (CF) [MIM:219700]: A common generalized
CC       disorder. {ECO:0000269|PubMed:1}. Note=The disease is caused by variants
CC       affecting the gene represented in this entry.
CC   ---------------------------------------------------------------------------
CC   Copyrighted by the UniProt Consortium
FT   VARIANT         508
FT                   /note="Missing (in CF and CBAVD; most common; impairs
FT                   folding)"
FT   VARIANT         551
FT                   /note="G -> D (in CF; dbSNP:rs75527207)"
FT   VARIANT         31
FT                   /note="R -> C (in dbSNP:rs1800073)"
SQ   SEQUENCE   1480 AA;  168142 MW;  B26A8A3B5B2B7C2A CRC64;
     MQRSPLEKAS
//
ID   CFTR_MOUSE              Reviewed;        1476 AA.
AC   P26361;
DE   RecName: Full=Cystic fibrosis transmembrane conductance regulator;
GN   Name=Cftr;
GN   and
GN   Name=Cftr2;
OX   NCBI_TaxID=10090;
CC   -!- FUNCTION: A channel. {ECO:0000250|UniProtKB:P13569}.
SQ   SEQUENCE   1476 AA;  167855 MW;  0 CRC64;
//
ID   X_CANLF                 Reviewed;        10 AA.
AC   Q00001;
DE   RecName: Full=Dog protein;
OX   NCBI_TaxID=9615;
SQ   SEQUENCE   10 AA;  1000 MW;  0 CRC64;
//
"""
def mesh_record(ui, name, tree, concepts):
    return (f"<DescriptorRecord><DescriptorUI>{ui}</DescriptorUI><DescriptorName><String>{name}</String></DescriptorName>"
            f"<TreeNumberList><TreeNumber>{tree}</TreeNumber></TreeNumberList><ConceptList>{concepts}</ConceptList></DescriptorRecord>")


MESH = "<DescriptorRecordSet>" + mesh_record("D009203", "Myocardial Infarction", "C14.280.647.500", """
 <Concept PreferredConceptYN="Y"><ConceptUI>M1</ConceptUI><ScopeNote>NECROSIS of the MYOCARDIUM caused by an obstruction of the blood supply to the heart.</ScopeNote>
  <ConceptRelationList><ConceptRelation RelationName="NRW"><Concept1UI>M1</Concept1UI><Concept2UI>M2</Concept2UI></ConceptRelation></ConceptRelationList>
  <TermList><Term IsPermutedTermYN="N"><String>Myocardial Infarction</String></Term><Term IsPermutedTermYN="Y"><String>Infarction, Myocardial</String></Term><Term IsPermutedTermYN="N"><String>Heart Attack</String></Term></TermList></Concept>
 <Concept PreferredConceptYN="N"><ConceptUI>M2</ConceptUI><TermList><Term IsPermutedTermYN="N"><String>Myocardial Infarct</String></Term></TermList></Concept>""") + mesh_record(
    "D017202", "Myocardial Ischemia", "C14.280.647", "") + mesh_record("D002170", "Canada", "Z01.107", "") + "</DescriptorRecordSet>"
CHEBI = r"""format-version: 1.2

[Term]
id: CHEBI:27732
name: caffeine
subset: 3:STAR
def: "A trimethylxanthine in which the three methyl groups are \"located\" at positions 1, 3, and 7." []
synonym: "1,3,7-trimethyl-3,7-dihydro-1H-purine-2,6-dione" EXACT IUPAC:NAME [IUPAC]
property_value: chemrof:generalized_empirical_formula "C8H10N4O2" xsd:string
property_value: chemrof:charge "0" xsd:string
property_value: chemrof:mass "194.19076" xsd:string
is_a: CHEBI:27134 ! trimethylxanthine
relationship: RO:0000087 CHEBI:35337 ! has role central nervous system stimulant

[Term]
id: CHEBI:1
name: wrong one
subset: 3:STAR
property_value: chemrof:generalized_empirical_formula "C17H28N4O2" xsd:string
property_value: chemrof:inchi_string "InChI=1S/C8H10N4O2/c1-10" xsd:string
is_a: CHEBI:27134 ! trimethylxanthine

[Term]
id: CHEBI:27134
name: trimethylxanthine
subset: 2:STAR

[Term]
id: CHEBI:35337
name: central nervous system stimulant
subset: 3:STAR

[Typedef]
id: RO:0000087
name: has role
""" + "".join(f"\n[Typedef]\nid: X:{n}\nname: {r}\n" for n, r in enumerate((
    "has part", "is conjugate base of", "is conjugate acid of", "is enantiomer of", "is tautomer of", "has functional parent", "has parent hydride")))


def usda_zip(path):
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("d/food.csv", '"fdc_id","data_type","description","food_category_id","publication_date"\n"1","sr_legacy_food","Milk, whole","1","2019-04-01"\n"2","branded_food","Brand milk","1","2019-04-01"\n')
        z.writestr("d/nutrient.csv", '"id","name","unit_name","nutrient_nbr","rank"\n"1008","Energy","KCAL","208","300"\n"1003","Protein","G","203","600"\n"1087","Calcium, Ca","MG","301","5300"\n"1005","Carbohydrate, by difference","G","205","1110"\n"1050","Carbohydrate, by summation","G","205.2","1120"\n')
        z.writestr("d/food_nutrient.csv", '"id","fdc_id","nutrient_id","amount"\n"1","1","1008","61"\n"2","1","203","3.15"\n"3","1","1087","113"\n"4","2","1008","99"\n"5","1","205","4.8"\n')
        z.writestr("d/food_category.csv", '"id","code","description"\n"1","0100","Dairy and Egg Products"\n')
        z.writestr("d/measure_unit.csv", '"id","name"\n"9999","undetermined"\n')
        z.writestr("d/food_portion.csv", '"id","fdc_id","amount","measure_unit_id","portion_description","modifier","gram_weight"\n"1","1","1","9999","","cup","244"\n')


class Bases(unittest.TestCase):
    def run_base(self, base, name, content):
        with tempfile.TemporaryDirectory() as src, tempfile.TemporaryDirectory() as lib:
            if callable(content):
                content(os.path.join(src, name))
            else:
                with open(os.path.join(src, name), "w", encoding="utf-8") as f:
                    f.write(content)
            subprocess.run([sys.executable, "-I", os.path.join(HERE, "knowledge_bases.py"), base, src, lib], check=True, stdout=subprocess.DEVNULL)
            (pack,) = os.listdir(lib)
            with open(os.path.join(lib, pack, "facts.jsonl"), encoding="utf-8") as f:
                rows = [json.loads(l) for l in f]
            with open(os.path.join(lib, pack, "pack.json"), encoding="utf-8") as f:
                self.assertEqual(json.load(f)["facts"], len(rows))
        self.assertEqual(len({(r["thing"].lower(), r["property"].lower(), r["scope"].lower()) for r in rows}), len(rows), "no false disagreements")
        return {(r["thing"], r["property"], r["scope"]): r["value"] for r in rows}

    def test_proteins(self):
        f = self.run_base("uniprot", "uniprot_human.txt", PROTEINS)
        t = "Cystic fibrosis transmembrane conductance regulator"
        self.assertEqual(f[t, "function (what it does)", "human"], "Epithelial ion channel that plays an important role in the regulation of epithelial ion- and water transport. Mediates ATP-dependent transport.")
        self.assertEqual(f[t, "where in the cell it works", "human; inferred, not shown by experiment"], "Apical cell membrane; Multi-pass membrane protein.")
        self.assertEqual(f[t, "proteins it was seen to bind, by gene", "human; 3 or more experiments"], "NHERF1; HSPA1B")
        self.assertEqual(f[t, "reaction it speeds up", "human"], "ATP + H2O = ADP + phosphate + H(+)")
        self.assertEqual(f[t, "other names", "human"], "CFTR; Channel conductance-controlling ATPase")
        self.assertEqual(f[t, "known mutations", "human; found in Cystic fibrosis; position: change"], "508: missing; 551: G -> D")
        self.assertEqual(f["Cystic fibrosis", "gene that causes it", "human"], f"CFTR ({t})")
        self.assertEqual(f["Cystic fibrosis", "description", ""], "A common generalized disorder.")
        self.assertEqual(f["CFTR gene", "protein it makes", "human"], t)
        self.assertEqual(f[t + " (mouse)", "function (what it does)", "inferred, not shown by experiment"], "A channel.")
        self.assertEqual(f[t + " (mouse)", "gene that makes it", ""], "Cftr; Cftr2")
        self.assertEqual(f["Cftr2 gene (mouse)", "protein it makes", ""], t)
        self.assertFalse(any("Dog" in k[0] for k in f), "only the chosen species")

    def test_medical_terms(self):
        f = self.run_base("mesh", "desc2026.xml", MESH)
        t = "Myocardial Infarction"
        self.assertEqual(f[t, "other names", "MeSH"], "Heart Attack")
        self.assertEqual(f[t, "filed under (broader terms)", ""], "Myocardial Ischemia")
        self.assertEqual(f["Myocardial Ischemia", "narrower terms", ""], t)
        self.assertEqual(f[t, "narrower names filed with it", "not the same thing"], "Myocardial Infarct")
        self.assertFalse(any(k[0] == "Canada" for k in f))

    def test_chemicals(self):
        f = self.run_base("chebi", "chebi.obo", CHEBI)
        self.assertEqual(f["caffeine", "formula", ""], "C8H10N4O2")
        self.assertEqual(f["caffeine", "kind of", ""], "trimethylxanthine")
        self.assertEqual(f["caffeine", "used or acting as (role)", ""], "central nervous system stimulant")
        self.assertIn('"located" at', f["caffeine", "definition (chemical)", ""])
        self.assertNotIn(("caffeine", "charge", ""), f)
        self.assertNotIn(("wrong one", "formula", ""), f, "its formula contradicts its structure")
        self.assertIn(("wrong one", "kind of", ""), f)
        self.assertFalse(any(k[0] == "trimethylxanthine" for k in f), "hand-checked only")

    def test_foods(self):
        f = self.run_base("usda", "FoodData_Central_sr_legacy_food_csv_2018-04.zip", usda_zip)
        s = "per 100 g; USDA SR Legacy, 2018"
        self.assertEqual(next(v for k, v in f.items() if k[1].startswith("nutrition") and k[2] == s), "energy 61 kcal, protein 3.15 g, carbohydrate 4.8 g")
        self.assertEqual(f["Milk, whole", "weight of a serving", "USDA SR Legacy, 2018"], "1 cup = 244 g")
        self.assertFalse(any("Brand" in k[0] for k in f))


if __name__ == "__main__":
    unittest.main()
