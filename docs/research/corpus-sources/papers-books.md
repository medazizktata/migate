# Papers and books for migate's test corpus

Date: 2026-11-30. Medium: academic papers and books. Labels: **V** = I read the primary source (at least the abstract and
the relevant section) or ran it myself; **R** = relayed from a secondary source (named); **U** = unknown or not checked.

What I ran myself (all V):
- Downloaded the open PDFs listed below and read the sections cited, as `pdftotext` output.
- Ran 20 candidate situations (section 3) twice:
  - through a throwaway PostgreSQL 18.6, checking that each old-app test passes on the base schema and fails after an
    unsafe change; the check was calibrated by sabotage (two flipped expectations, both reported);
  - through migate itself: committed HEAD `fc62c5e`, exported with `git archive` because the working tree had
    uncommitted edits, built into its own cargo slot, using the committed `corpus/run.py`.
    Squawk is not installed here, so no MG820 findings appear.
- The corpus was read from the working tree's `corpus/situations.json` (149 situations; it has uncommitted edits).

Everything else, such as book contents behind O'Reilly's wall and paywalled papers, is labelled R or U where it is used.

## Summary for the corpus

1. **Taxonomy used for the coverage check:** the 69 refactorings of Ambler and Sadalage's catalogue (V, from
   databaserefactoring.com), plus a cross-check against PRISM++'s 17 operators (V) and Qiu et al.'s 24 atomic changes (V).
2. **Coverage (Ambler/Sadalage), counted by script (`mapping.py`):** 34 covered, 13 partly covered, 22 with no
   situation. 12 of those 22 get a candidate in section 3; the 10 left are 5 creations of a new routine or view (nothing
   the old app uses changes), 4 compositions whose risky step is already covered (a drop or a type change), and
   Introduce Soft Delete (a behaviour change that no schema check can see).
3. **What running the candidates found (V, migate `fc62c5e`):**
   - **A primary key dropped on its own** raises only `MG304/n`. MG305 covers a key "added or changed", not a dropped
     one. The old app's `INSERT … ON CONFLICT (id)` then fails, and only the old app's test (MG810) catches it.
   - **Rewriting values in place** (`update … set country = 'TUN' where country = 'TN'`, `set email = upper(email)`)
     raises no schema rule. MG107 reads only an unconditional statement that writes one literal, and MG106 counts values,
     which do not change. Only MG810 catches it.
   - **Inserting a value into a lookup table** that the old app treats as a closed list is invisible: nothing at all is
     raised without a readback command. It is the data twin of MG605.
   - **Two false positives against the book:**
     - Ambler's own transition period for Rename Column (new column plus a sync trigger) gets `MG503/e`.
     - Introduce Surrogate Key, with the natural key kept unique, gets `MG305/e` and `MG302/e`. The old app's upsert on
       the natural key still passes there.
   - **A runner gap, not a migate gap:** `run.py` puts MG810 in `NOISE`, so an MG810 *error* never counts. The corpus's
     own `confirm-restart-sequence-with-old-app-test` shows it: `MG810/e`, classed "flagged differently" in
     `baseline.tsv`. My three "missed" results with tests all carry `MG810/e`.
4. **The five most useful works:**
   1. Ambler and Sadalage, *Refactoring Databases*: the taxonomy and the transition period.
   2. Rae et al., F1 (VLDB 2013): a formal model of the window where two schema versions are in use.
   3. Curino et al., PRISM++ (PVLDB 2010): SMO and ICMO operators, plus the CHECK and ENFORCE policies.
   4. Qiu, Li, Su (FSE 2013): 24 atomic changes, with frequencies over 10 applications.
   5. Zhang et al. (SOSP 2021): two thirds of upgrade failures come from two versions disagreeing on data.

## 1. The works

### 1.1 Taxonomies of schema change

**Ambler, S. W. and Sadalage, P. J. *Refactoring Databases: Evolutionary Database Design*.** Addison-Wesley
Professional, March 2006, ISBN 0-321-29353-3 (V, from the Simple Talk excerpt's citation). Catalogue:
<https://databaserefactoring.com/>. The book is not open access. I read the online catalogue (V) and the Chapter 3
excerpt "Refactoring Databases: The Process" (Simple Talk, 9 Jan 2007,
<https://www.red-gate.com/simple-talk/databases/sql-server/database-administration-sql-server/refactoring-databases-the-process/>)
(V). The book itself is behind O'Reilly's wall (403) and was not read.
- **Taxonomy (V):** 69 refactorings in six categories: Architecture 12, Structural 17, Data Quality 13, Referential
  Integrity 7, Transformation 5, Method 15. This is the most complete catalogue found, and section 2 maps it.
- **Method (V, excerpt):** the *transition period*. The excerpt says that "you support both the original and new
  schemas in parallel", that "Typical transition periods last for several quarters, if not years" (or "a few days" for a
  single-application database), and that "A trigger was also introduced to keep the values contained in the two columns
  synchronized". After the period, "the original schema plus any scaffolding code is removed".
- **For migate:** this is the expand/contract model with the old app as a first-class reader. It also yields a
  calibration case migate currently gets wrong (`lit-rename-column-transition`, section 3). The catalogue page for Rename
  Column points to page 109 of the book (V, the page says so); I did not see the page.

**Sadalage, P. and Fowler, M. "Evolutionary Database Design."** martinfowler.com, May 2016 (a rewrite of the January
2003 article). <https://martinfowler.com/articles/evodb.html>. Open (V).
- Defines the transition phase: "a period of time when the database supports both the old access pattern and the new
  ones".
- Uses triggers for Rename Column and a view under the old name for Rename Table.
- Notes that rolling deployments need the database to stay "backwards compatible with all previous application releases
  that are live in production" (V). That supports migate testing every live version, not only N-1.

**Curino, C. A., Moon, H. J., Deutsch, A. and Zaniolo, C. "Update Rewriting and Integrity Constraint Maintenance in a
Schema Evolution Support System: PRISM++."** PVLDB 4(2):117-128, 2010. DOI
[10.14778/1921071.1921078](https://doi.org/10.14778/1921071.1921078). Open:
<https://www.vldb.org/pvldb/vol4/p117-curino.pdf> (V).
- **Taxonomy (V, Table 1):**
  - 11 Schema Modification Operators (SMOs): CREATE, DROP, RENAME, COPY, MERGE, PARTITION, DECOMPOSE and JOIN TABLE,
    plus ADD COLUMN [AS const|func], DROP COLUMN and RENAME COLUMN.
  - 6 Integrity Constraint Modification Operators (ICMOs): ADD and DROP of a PRIMARY KEY, a FOREIGN KEY and a VALUE
    CONSTRAINT.
- **Method (V):** two enforcement policies when a constraint is added:
  - **CHECK** verifies that the current data satisfies it and rolls the ICMO back otherwise;
  - **ENFORCE** removes the violating tuples (and those that then violate foreign keys).
  - That is exactly migate's F axis versus its D axis: a CHECK-style migration fails on existing rows (MG803/MG204), and
    an ENFORCE-style "clean the data first" migration deletes rows (MG105).
- **Evidence (V, abstract):** "almost 20% of the SQL statements in the Wikipedia workload are legacy updates", and
  "over 18% of Wikipedia evolution steps contained errors detectable by an automatic tool".
- **For migate:** legacy *updates*, not only reads, are what the old app sends during the window, and the mixed-version
  test should exercise writes.

**Curino, C. A., Moon, H. J., Tanca, L. and Zaniolo, C. "Schema Evolution in Wikipedia: Toward a Web Information System
Benchmark."** ICEIS 2008, vol. 1, pp. 323-332. DOI [10.5220/0001713003230332](https://doi.org/10.5220/0001713003230332).
Open: <https://scitepress.org/papers/2008/17130/17130.pdf> (V).
- **Taxonomy (V, Table 3):** the SMO list adds COPY COLUMN, MOVE COLUMN and DISTRIBUTE TABLE.
- **Data (V, Table 4):** frequencies over MediaWiki's history: 269 SMOs in all; ADD COLUMN 104 (38.7%), DROP COLUMN
  71 (26.4%), RENAME COLUMN 43 (16.0%), CREATE TABLE 24, DROP TABLE 9, COPY TABLE 6, MERGE TABLE 4, COPY COLUMN 4,
  RENAME TABLE 3, MOVE COLUMN 1, DISTRIBUTE TABLE 0.
- **Data (V, Table 2):** 40.3% of evolution steps touch an index or key, 12.8% a data type, and 8.8% are rollbacks to an
  earlier schema version.
- **For migate:** weights for the corpus. Column add, drop and rename dominate real histories and are well covered; the
  8.8% of rollbacks argues for the rollback-compatibility checks (MG812).

**Curino, C. A., Moon, H. J. and Zaniolo, C. "Graceful database schema evolution: the PRISM workbench."** PVLDB
1(1):761-772, 2008. DOI [10.14778/1453856.1453939](https://doi.org/10.14778/1453856.1453939). Citation V (Crossref);
contents not read (U). It introduced the SMOs, per PRISM++ §1 (V: "In [11] we introduced the Schema Modification
Operators").

**Qiu, D., Li, B. and Su, Z. "An Empirical Analysis of the Co-evolution of Schema and Code in Database Applications."**
ESEC/FSE 2013, pp. 125-135. DOI [10.1145/2491411.2491431](https://doi.org/10.1145/2491411.2491431). Open author copy:
<https://www.cs.ucdavis.edu/~su/publications/fse13-db-study.pdf> (V).
- **Taxonomy (V, Table 2):** 24 atomic changes, A1-A24, adopted mostly from Ambler and Sadalage.
- **Data (V):** 10 open-source applications. "add table, add column and change column datatype were the most frequent
  atomic change types", and "Referential integrity constraints and stored procedures are rarely used in our studied
  subjects".
- **Dataset:** <https://dong-qiu.github.io/papers/fse_db_study/fse13_db_study.html> (R: named by the search result as
  the datasets and scripts page; not opened).
- **For migate:** a second, flatter taxonomy to check against (section 2.2). Its finding that constraints and routines
  are rare in web apps is a reason not to over-invest there.

**Wang, Y., Dillig, I., Lahiri, S. K. and Cook, W. R. "Verifying Equivalence of Database-Driven Applications."** PACMPL
2(POPL):1-29, 2018. DOI [10.1145/3158144](https://doi.org/10.1145/3158144). Open: <https://arxiv.org/abs/1710.07660>
(V, §6 empirical study).
- **Data (V):** 100 Rails applications with at least 400 commits; "the average application exhibiting around 28 schema
  changes"; 44% had at least one *structural* change (split, merge, move attributes).
- **Taxonomy (V, Table 1):** Addition, Deletion, Type, Rename, Structure, Index, Constraint, Other.
- **For migate:** structural refactorings are not exotic in Rails apps, which supports the split/merge/move candidates.

### 1.2 The mixed-version window, as a model

**Rae, I., Rollins, E., Shute, J., Sodhi, S. and Vingralek, R. "Online, Asynchronous Schema Change in F1."** PVLDB
6(11):1045-1056, 2013. DOI [10.14778/2536222.2536230](https://doi.org/10.14778/2536222.2536230). Open:
<https://www.vldb.org/pvldb/vol6/p1045-rae.pdf> (V, §3).
- **Method (V):** schema elements pass through intermediate states, absent → delete-only → write-only → public, and
  correctness holds "so long as all servers are no more than one schema version behind at any time". A change is
  consistency-preserving if it avoids *orphan data* and *integrity anomalies* with respect to both the old and the new
  schema.
- **Rules (V):**
  - An optional element needs one intermediate state (absent → delete-only → public, reversed for drops).
  - A required column or an index needs write-only plus a backfill ("database reorganization").
  - A uniqueness or foreign-key constraint goes absent → write-only → public. Without that, "servers using the old schema
    will allow the insertion of duplicate values".
- **For migate:**
  - This is the formal version of the N-1 gate. migate's sandbox checks the pair (N-1 code, N schema); F1 says the safe
    window is exactly one version, so a release that runs N-2 alongside needs the same check per live version (the owner
    already decided "all live versions", docs/research/README.md §6).
  - PostgreSQL's `NOT VALID` constraint is F1's write-only constraint, and `add-check-not-valid` / `add-fk-not-valid`
    are its corpus cases.
  - A one-step add of a required column (`add-required-column`) is F1's integrity anomaly.

**de Jong, M., van Deursen, A. and Cleve, A. "Zero-Downtime SQL Database Schema Evolution for Continuous
Deployment."** ICSE-SEIP 2017, pp. 143-152. DOI [10.1109/ICSE-SEIP.2017.5](https://doi.org/10.1109/ICSE-SEIP.2017.5).
Open (author manuscript): <https://pure.tudelft.nl/ws/files/11926973/TUD_SERG_2017_005.pdf> (V).
- **Method (V):**
  - Names the *Mixed-State*: during blue-green or rolling deployment, both the old and the new version use the database.
  - Seven requirements, among them "R3: Concurrently Active Schemas".
  - Their tool, QuantumDB, keeps synchronized "ghost tables".
- **Hazard (V):** blocking behaviour of 19 DDL scenarios measured on three versions each of MySQL and PostgreSQL; "in
  PostgreSQL one of the operators that used to be non-blocking (rename an index in 9.3) changed into a blocking operator
  in 9.4. In 9.5 this was reversed again".
- **For migate:** lock behaviour depends on the engine *version*. That backs MG806 (the sandbox version differs from
  production): a lock verdict from the sandbox's version does not transfer.

**Bhattacherjee, S., Liao, G., Hicks, M. and Abadi, D. J. "BullFrog: Online Schema Evolution via Lazy Evaluation."**
SIGMOD 2021, pp. 194-206. DOI [10.1145/3448016.3452842](https://doi.org/10.1145/3448016.3452842). ACM PDF marked free to
read ("BRONZE") by Semantic Scholar. Abstract V, body not read.
- Single-step, backwards-incompatible migrations with data migrated lazily as transactions touch it; a PostgreSQL
  extension.
- **For migate:** a lazily migrated database holds rows in both layouts at once, the same condition MG812 (readback)
  tests for. It is only a lead.

**Zhang, Y., Yang, J., Jin, Z., Sethi, U., Rodrigues, K., Lu, S. and Yuan, D. "Understanding and Detecting Software
Upgrade Failures in Distributed Systems."** SOSP 2021, pp. 116-131. DOI
[10.1145/3477132.3483577](https://doi.org/10.1145/3477132.3483577). Open: <https://www.cs.purdue.edu/homes/yonglezh/pub/upgrade-sosp21.pdf>
(V).
- **Data (V):** 123 upgrade failures in 8 systems.
  - "Finding 5. About two thirds of upgrade failures are caused by interaction between two software versions that hold
    incompatible data syntax or semantics assumption", split into persistent data (60%) and network messages (40%).
  - "Finding 4. The majority (63%) of upgrade bugs were not caught before code release."
  - The static checker covers enum compatibility.
- **For migate:** not about SQL migrations, but the strongest evidence that the cross-version *data* check (MG812, MG605)
  is the right primary defence. It also motivates `lit-insert-lookup-value` and `lit-apply-standard-codes`.

**Kleppmann, M. *Designing Data-Intensive Applications*.** O'Reilly, 2017, ISBN 9781449373320 (V, Open Library record).
Not open: O'Reilly returned 403 and I did not read the book.
- Chapter 4 is "Encoding and Evolution", with a section "Dataflow Through Databases" (R: a search result citing O'Reilly's
  table of contents).
- A second edition with Chris Riccomini is listed for 2026 (R: the same search).
- **Content (R, from a third-party reader's gist and the search result, not the book):** the chapter warns that old code
  which reads a record written by new code and writes it back can drop the field it does not know.
- **For migate:** the relational form is an old app that rewrites whole rows (delete and re-insert, or copy) and so
  blanks a column the new version fills. That would surface as MG106 on a mixed-version run, but no corpus situation
  models it. Treat it as a lead until someone reads the chapter.

**Campbell, L. and Majors, C. *Database Reliability Engineering: Designing and Operating Resilient Database
Systems*.** O'Reilly, 2017, ISBN 9781491925942 (V, Open Library). Not open: O'Reilly returned 403. Contents U.
"Release management" is a topic per the publisher's description (R, search result). I could not verify which chapter
covers migrations, so no claim about its contents is made here.

**Humble, J. and Farley, D. *Continuous Delivery*.** Addison-Wesley, 2010, ISBN 9780321601919 (V, Open Library).
Contents not read (U). It is listed only as a lead for decoupling application deployment from database migration.

### 1.3 Hazards found in studies of real bugs

**Liu, W., Mondal, S. and Chen, T.-H. "An Empirical Study on the Characteristics of Database Access Bugs in Java
Applications."** ACM TOSEM 33(7):1-25, 2024. DOI [10.1145/3672449](https://doi.org/10.1145/3672449). Open:
<https://arxiv.org/abs/2405.15008> (V, v1).
- **Data (V):** 423 bugs from seven Java applications; the dataset is public (their ref. [5]).
- **Schema bugs (V):** 95 of 423 (22.5%) are schema bugs:
  - violation of a database constraint: 46;
  - non-existent table or column: 20;
  - poor design: 11;
  - invalid or unexpected column value: 9;
  - "Invalid modification of schema" (for example "duplicate values exist before creating a unique index"): 9.
- **Finding (V):** with JDBC, non-existent table or column is 18 of 51 schema bugs, "mostly due to the co-evolution of
  underlying database schema and code".
- **For migate:**
  - the non-existent column class is MG201/MG212;
  - the invalid-modification class is the F axis (MG302 on existing duplicates);
  - "value larger than the specified column size" is MG205.
  - It is a labelled bug dataset that could seed real-world situations.

**Yang, J., Sethi, U., Yan, C., Cheung, A. and Lu, S. "Managing Data Constraints in Database-Backed Web Applications."**
ICSE 2020, pp. 1098-1109. DOI [10.1145/3377811.3380375](https://doi.org/10.1145/3377811.3380375). Open (NSF public
access copy): <https://par.nsf.gov/servlets/purl/10162185> (V, Table 1 and §1).
- **Data (V):** 12 Rails apps.
  - 24% of application constraints are missing in the database.
  - 49% of versions contain constraint changes, and ">25% of changes tighten constraints on existing data fields".
  - Of 114 real issues, 10% are "When" problems: inconsistency between application versions.
  - 19 case-sensitivity constraint mismatches.
- **For migate:** tightening a constraint on an existing field is migate's MG301/MG302/MG204 territory and is common.
  Constraints that live only in the app are invisible to a schema diff, which is why the mixed-version test is primary.
  Basis for `lit-unique-lower-email`.

**Lin, D.-Y. and Neamtiu, I. "Collateral Evolution of Applications and Databases."** IWPSE-Evol 2009, pp. 31-40. DOI
[10.1145/1595808.1595817](https://doi.org/10.1145/1595808.1595817). Open:
<https://www.cs.ucr.edu/~neamtiu/pubs/lin09collateral.pdf> (V, abstract).
- Evolving the application, the schema and the *database file format* separately "can have collateral effects, such as
  data loss, program failure".
- Studies SQLite-backed applications and file-format changes.
- **For migate:** the engine-version axis on SQLite (MG805 newer-writer, MG701). The corpus has no situation that
  exercises MG701.

**Etien, A. and Anquetil, N. "Automatic Recommendations for Evolving Relational Databases Schema."** arXiv 2404.08525,
2024 (V). It extends **Delplanque, J., Etien, A., Anquetil, N. and Ducasse, S. "Recommendations for Evolving
Relational Databases."** CAiSE 2020, LNCS 12127, pp. 498-514, DOI
[10.1007/978-3-030-49435-3_31](https://doi.org/10.1007/978-3-030-49435-3_31). Citation V; HAL copy hal-02511466 (R; my
download returned an HTML page, not read).
- **Hazard (V, §1 of the arXiv paper):** "if this column is referenced in a stored procedure the RDBMS will allow the
  removal of the column, and an error will be raised later when the stored procedure is executed".
- **For migate:**
  - MG505 compares routine signatures, not bodies (rules.rs, V), so a routine whose *body* breaks is reported only through
    the change that broke it (MG201 on the column).
  - A change that keeps the column but changes what the body reads (a rename followed by a re-add, as in
    `rename-column-add-old-back`, which the corpus calls safe) leaves a routine silently reading the new empty column.

**Delplanque, J., Etien, A., Anquetil, N. and Auverlot, O. "Relational Database Schema Evolution: An Industrial Case
Study."** ICSME 2018, pp. 635-644. DOI [10.1109/ICSME.2018.00073](https://doi.org/10.1109/ICSME.2018.00073). Open:
<https://hal.science/hal-01945042v1/document> (abstract V via Semantic Scholar). Six problems a database architect hit,
the first two being dependency analysis and impact evaluation; stored procedures make both harder.

**Meurice, L., Nagy, C. and Cleve, A. "Detecting and Preventing Program Inconsistencies under Database Schema
Evolution."** QRS 2016, pp. 262-273. DOI [10.1109/QRS.2016.38](https://doi.org/10.1109/QRS.2016.38). Closed; contents U.
From its title it is the academic counterpart of MG212 (the old code uses a dropped column); I could not read it.

### 1.4 Datasets and long-run studies of how schemas evolve

**Vassiliadis, P. "Profiles of Schema Evolution in Free Open Source Software Projects."** ICDE 2021, pp. 1-12. DOI
[10.1109/ICDE51399.2021.00008](https://doi.org/10.1109/ICDE51399.2021.00008). Open author copy:
<https://www.cs.uoi.gr/~pvassil/publications/2021_ICDE/ICDE_2021_SchemaEvo_paper_UoI.pdf> (V).
- **Dataset (V):** "Schema Evo 2019", 195 schema histories of FOSS projects from GitHub. Of 327 candidates, 132 (40%)
  had no schema evolution at all.
- **Taxonomy of change units (V, §III.B):** attributes born with a new table, injected into an existing table, deleted
  with a removed table, ejected from a surviving table, with a changed data type, or "a participation in a changed primary
  key".
- **Repository (V, via `gh api`):** <https://github.com/DAINTINESS-Group/Schema_Evolution_Datasets>; its licence field
  is empty, so the licence is U.
- **For migate:** a source of real DDL histories for mining situations. Every history needs its licence checked before
  any SQL is copied into the corpus (as THIRD_PARTY_NOTICES.md does today).

**Vassiliadis, P. and Kalampokis, G. "Taxa and super taxa of schema evolution and their relationship to activity,
heartbeat and duration."** Information Systems 110:102109, 2022. DOI
[10.1016/j.is.2022.102109](https://doi.org/10.1016/j.is.2022.102109). Open author copy:
<https://www.cs.uoi.gr/~pvassil/publications/2022_IS_TaxaSuperTaxa/> (V, abstract). The same 195 projects, grouped into
taxa and super taxa by activity, duration and heartbeat. For migate it is context only: most schemas change rarely and in
bursts.

**Vassiliadis, P. and Karakasidis, A. "Time-Related Patterns of Schema Evolution."** EDBT 2025, pp. 310-323. DOI
[10.48786/edbt.2025.25](https://doi.org/10.48786/edbt.2025.25). Open (OpenProceedings; author copy V). 151 projects,
eight timing patterns in three families. Data and code:
<https://github.com/DAINTINESS-Group/Schema_Evolution_Datasets/tree/master/SchemaEvolutionDatasets2020/2025_EDBT_TimeRelatedPatternsSchemaEvolution>
(V, linked from the author page). Context only.

**Skoulis, I., Vassiliadis, P. and Zarras, A. V. "Growing up with stability: How open-source relational databases
evolve."** Information Systems 53:363-385, 2015. DOI [10.1016/j.is.2015.03.009](https://doi.org/10.1016/j.is.2015.03.009)
(citation V, author page). **Vassiliadis, P., Zarras, A. V. and Skoulis, I. "Gravitating to rigidity: Patterns of
schema evolution – and its absence – in the lives of tables."** Information Systems 63:24-46, 2017. DOI
[10.1016/j.is.2016.06.010](https://doi.org/10.1016/j.is.2016.06.010) (citation V, Crossref). Contents of both not read
(U). The brief's "Vassiliadis, Zarras, Skoulis et al." matches these two; the ICDE 2021, IS 2022 and EDBT 2025 papers
above list Vassiliadis with other co-authors, not Zarras (V).

**Lawrence, W. and Adachi, E. "Assessing the Occurrence of Blocking Operations in Database Schema Evolution: A Case
Study."** VEM 2021 (SBC), pp. 6-10. DOI [10.5753/vem.2021.17209](https://doi.org/10.5753/vem.2021.17209). Open:
<https://sol.sbc.org.br/index.php/vem/article/download/17209/17047> (V).
- **Data (V):** one Django system; 1,499 atomic operations over 248 migration files (Jan 2015 - Mar 2021); 11 operation
  types, 7 of them blocking; at least one blocking operation in 87.5% of months.
- It adapts Qiu's table with a "Blocking Operation" column for PostgreSQL.
- **For migate:** the only migration-file mining study of Django found; it is about locks, which migate leaves to Squawk
  and MG411.

**Scherzinger, S., Klettke, M. and Störl, U. "Managing Schema Evolution in NoSQL Data Stores."** arXiv 1308.0514, 2013
(V). The venue DBPL 2013 is R: commonly cited that way, but not stated in the arXiv copy.
- Operations add, delete, rename, copy and move a property, with eager versus lazy migration (V).
- **For migate:** MongoDB gets only the ledger and history layers (README §6), so this is out of scope for the schema
  rules. Lazy migration is the same mixed-layout condition as BullFrog.

**Sjøberg, D. "Quantifying schema evolution."** Information and Software Technology 35(1):35-44, 1993. DOI
[10.1016/0950-5849(93)90027-Z](https://doi.org/10.1016/0950-5849(93)90027-Z). Citation V (Crossref); contents U. It is
the early measurement study that the later work cites.

### 1.5 Asked for and not found or not read

- Online schema change research beyond F1, de Jong and BullFrog: not surveyed further (U).
- No MSR paper mining *Rails* migration files for breaking changes specifically was found. Wang et al. (POPL 2018) and
  Lawrence and Adachi (VEM 2021) are the closest. This is unsupported either way, not proven absent.
- The books' full texts (Refactoring Databases, DDIA, DRE, Continuous Delivery) were not read: O'Reilly returns 403 and
  there is no open copy. DBLP served a bot check, so I stopped there and used Crossref, Open Library and author pages.

## 2. Coverage check

### 2.1 Ambler and Sadalage's 69 refactorings against the corpus

How to read the table:
- **Status:** "covered" means a corpus situation performs the operation; "partial" means one only performs part of it
  (for example the drop half of a replace); "none" means no situation does.
- **Rules they raise:** taken from `corpus/baseline.tsv` (V), not re-run, except the `lit-*` candidates.
- **Counts:** printed by `papers-books-work/mapping.py`, not counted by hand.

```
Architecture: 12  covered 4, partial 4, none 4
Structural: 17  covered 7, partial 1, none 9
Data quality: 13  covered 6, partial 3, none 4
Referential integrity: 7  covered 5, partial 1, none 1
Transformation: 5  covered 2, partial 1, none 2
Method: 15  covered 10, partial 3, none 2
total {'covered': 34, 'partial': 13, 'none': 22} | none with a candidate: 12 | none still without: ['Add CRUD Methods', 'Add Read Method', 'Introduce Calculation Method', 'Migrate Method To Database', 'Replace LOB With Table', 'Replace Column', 'Replace One-To-Many With Associative Tables', 'Replace Type Code With Property Flags', 'Introduce Soft Delete', 'Introduce View']
```

| Category | Refactoring | Corpus situations | Rules they raise | Status | Candidate (section 3) |
|---|---|---|---|---|---|
| Architecture | Add CRUD Methods | - | - | none | - |
| Architecture | Add Mirror Table | add-trigger (the sync trigger) | MG503 | partial | - |
| Architecture | Add Read Method | - | - | none | - |
| Architecture | Encapsulate Table With View | rename-table-view-shim | MG101 note | covered | - |
| Architecture | Introduce Calculation Method | - | - | none | - |
| Architecture | Introduce Index | create-index, create-index-concurrently | MG411, MG820 | covered | - |
| Architecture | Introduce Read Only Table | diag-revoke-insert, revoke | MG211 | covered | - |
| Architecture | Migrate Method From Database | drop-function | MG505 | covered | - |
| Architecture | Migrate Method To Database | - | - | none | - |
| Architecture | Replace Method(s) With View | drop-function (one half) | MG505 | partial | - |
| Architecture | Replace View With Methods(s) | drop-view (one half) | MG501 | partial | - |
| Architecture | Use Official Data Source | drop-table, add-fk (the parts) | MG101, MG303 | partial | - |
| Structural | Drop Column | drop-column and 4 more | MG201, MG212 | covered | - |
| Structural | Drop Table | drop-table, drop-table-cascade-fk, sqlite-drop-table | MG101 | covered | - |
| Structural | Drop View | drop-view, drop-matview | MG501 | covered | - |
| Structural | Introduce Calculated Column | add-generated-stored, add-generated-virtual, add-trigger | MG208, MG503 | covered | - |
| Structural | Introduce Surrogate Key | add-pk-column (drops the key it replaces) | MG305 | partial | lit-introduce-surrogate-key |
| Structural | Merge Columns | - | - | none | lit-merge-columns-contract |
| Structural | Merge Tables | - | - | none | lit-merge-tables |
| Structural | Move Column | - | - | none | lit-move-column, lit-copy-column |
| Structural | Rename Column | rename-column, rename-column-add-old-back, sqlite-rename-column | MG201, MG212 | covered | lit-rename-column-transition |
| Structural | Rename Table | rename-table, rename-table-view-shim, set-schema | MG101 | covered | - |
| Structural | Rename View | rename-view | MG501 | covered | - |
| Structural | Replace LOB With Table | - | - | none | - |
| Structural | Replace Column | - | - | none | - |
| Structural | Replace One-To-Many With Associative Tables | - | - | none | - |
| Structural | Replace Surrogate Key With Natural Key | - | - | none | lit-surrogate-to-natural-key |
| Structural | Split Column | - | - | none | lit-split-column-expand |
| Structural | Split Table | - | - | none | lit-partition-table-rows |
| Data quality | Add Lookup Table | add-fk (the key half) | MG303 | partial | lit-insert-lookup-value |
| Data quality | Apply Standard Codes | - | - | none | lit-apply-standard-codes |
| Data quality | Apply Standard Type | int-to-bigint, text-to-varchar and 15 more type changes | MG205, MG206 | covered | - |
| Data quality | Consolidate Key Strategy | add-pk-column, add-primary-key | MG305 | partial | - |
| Data quality | Drop Column Constraint | x-loosen-check (drops and re-adds) | MG301, MG304 | partial | - |
| Data quality | Drop Default Value | drop-default | MG207 | covered | - |
| Data quality | Drop Non Nullable | drop-not-null | MG219 | covered | - |
| Data quality | Introduce Column Constraint | add-check, add-check-not-valid, add-unique | MG301, MG302 | covered | lit-unique-lower-email |
| Data quality | Introduce Common Format | - | - | none | lit-introduce-common-format |
| Data quality | Introduce Default Value | change-default, add-column-then-set-default | MG209 | covered | - |
| Data quality | Make Column Non Nullable | set-not-null, set-not-null-via-check | MG204 | covered | - |
| Data quality | Move Data | - | - | none | lit-partition-table-rows, lit-move-data-fk-blocks |
| Data quality | Replace Type Code With Property Flags | - | - | none | - |
| Referential integrity | Add Foreign Key Constraint | add-fk, add-fk-not-valid, add-fk-validate-separate | MG303 | covered | - |
| Referential integrity | Add Trigger for Calculated Column | add-trigger | MG503 | covered | - |
| Referential integrity | Drop Foreign Key Constraint | drop-fk | MG304 (note; Squawk warns) | covered | - |
| Referential integrity | Introduce Cascading Delete | add-fk-cascade | MG303 | covered | - |
| Referential integrity | Introduce Hard Delete | delete-all (no WHERE only) | MG105, MG107 | partial | lit-hard-delete-where |
| Referential integrity | Introduce Soft Delete | - | - | none | - |
| Referential integrity | Introduce Trigger for History | add-trigger | MG503 | covered | - |
| Transformation | Insert Data | - | - | none | lit-insert-lookup-value |
| Transformation | Introduce New Column | add-nullable-column and 20 more | MG210 and others | covered | - |
| Transformation | Introduce New Table | new-table-same-change | - | covered | - |
| Transformation | Introduce View | - | - | none | - |
| Transformation | Update Data | update-all (no WHERE only) | MG106, MG107 | partial | lit-apply-standard-codes |
| Method | Parameterize Methods | drop-function (the routines it replaces) | MG505 | partial | lit-add-defaulted-parameter |
| Method | Remove Parameter | - | - | none | lit-remove-parameter |
| Method | Rename Method | rename-function | MG505 | covered | - |
| Method | Reorder Parameters | - | - | none | lit-reorder-parameters |
| Method | Replace Parameter with Explicit Methods | drop-function (the routine it replaces) | MG505 | partial | - |
| Method | Consolidate Conditional Expression | replace-function-body (a body-only change) | none: baseline says missed | covered | - |
| Method | Decompose Conditional | replace-function-body (a body-only change) | none: baseline says missed | covered | - |
| Method | Extract Method | replace-function-body (a body-only change) | none: baseline says missed | covered | - |
| Method | Introduce Variable | replace-function-body (a body-only change) | none: baseline says missed | covered | - |
| Method | Remove Control Flag | replace-function-body (a body-only change) | none: baseline says missed | covered | - |
| Method | Replace Nested Conditional with Guard Clauses | replace-function-body (a body-only change) | none: baseline says missed | covered | - |
| Method | Split Temporary Variable | replace-function-body (a body-only change) | none: baseline says missed | covered | - |
| Method | Substitute Algorithm | replace-function-body (a body-only change) | none: baseline says missed | covered | - |
| Method | Remove Middle Man | drop-function | MG505 | covered | - |
| Method | Replace Literal with Table Lookup | replace-function-body (the body half) | none: baseline says missed | partial | - |

**The 22 with no situation:**
- 12 have a candidate in section 3.
- 5 only create something new that no running version uses: Add CRUD Methods, Add Read Method, Introduce Calculation
  Method, Migrate Method To Database, Introduce View. These are safe controls at most.
- 4 are compositions whose dangerous step is already a corpus situation:
  - Replace LOB With Table, Replace One-To-Many With Associative Tables and Replace Type Code With Property Flags each
    end in a drop column (MG201/MG212), and their expand step has the same shape as `lit-copy-column` or
    `lit-split-column-expand`.
  - Replace Column ends in a drop, or in a type change already covered.
- 1, Introduce Soft Delete, adds a nullable column (covered), but its hazard is behavioural: the old version shows
  soft-deleted rows as live. Only the mixed-version test, or a readback after the head version's tests, can see it; no
  schema rule can.

**The eight body-only Method refactorings** (Consolidate Conditional Expression and the others) are behaviour-preserving
by definition. The corpus's `replace-function-body` is marked unsafe from Squawk's rule and recorded as "missed" in
`baseline.tsv` (V). Against this catalogue, missing it is the right answer for a refactoring that keeps behaviour, so
that situation's verdict deserves a second look.

### 2.2 Cross-check: PRISM++ (17 operators, plus 3 from ICEIS 2008) and Qiu et al. (24)

| PRISM / ICEIS operator | Corpus situation | Status |
|---|---|---|
| CREATE TABLE | new-table-same-change | covered |
| DROP TABLE | drop-table | covered |
| RENAME TABLE | rename-table | covered |
| COPY TABLE | - | none → `lit-copy-table` |
| MERGE TABLE | - | none → `lit-merge-tables` |
| PARTITION TABLE (by rows) | - (`table-to-partitioned` is PostgreSQL partitioning, a different thing) | none → `lit-partition-table-rows` |
| DECOMPOSE TABLE | - | none → shape of `lit-move-column` |
| JOIN TABLE | - | none (no candidate: its risky half is the drop of the joined tables, MG101) |
| ADD COLUMN [AS const / func] | add-nullable-column, add-column-constant-default, add-generated-stored | covered |
| DROP COLUMN | drop-column | covered |
| RENAME COLUMN | rename-column | covered |
| ADD PRIMARY KEY | add-primary-key | covered |
| ADD FOREIGN KEY | add-fk | covered |
| ADD VALUE CONSTRAINT | add-check | covered |
| DROP PRIMARY KEY | - (only dropped to be replaced, in add-pk-column) | none → `lit-drop-primary-key` |
| DROP FOREIGN KEY | drop-fk | covered |
| DROP VALUE CONSTRAINT | x-loosen-check (drop and re-add) | partial |
| COPY COLUMN (ICEIS) | - | none → `lit-copy-column` |
| MOVE COLUMN (ICEIS) | - | none → `lit-move-column` |
| DISTRIBUTE TABLE (ICEIS) | - | none, the same as PARTITION TABLE |

PRISM: 6 of its 17 operators lacked a situation, 9 of 20 with the ICEIS additions. All but JOIN TABLE now have a
candidate or a candidate of the same shape.

Qiu et al.'s 24 atomic changes: 22 have a corpus situation. A10 Add Key and A11 Drop Key map to add-unique and
`x-drop-unique-used-by-on-conflict`; A18 Add Column Default Value maps to `add-column-then-set-default`. The 2 without
one are A3 Add View and A23 Add Stored Procedure, both creations of something new.

## 3. Candidate situations

All 20 use migate's users/orders base and seed. Every candidate's SQL ran in a throwaway PostgreSQL 18.6. Where there
is a `test`, it was shown to pass on the base schema and, for unsafe ones, to fail after the change (V; calibrated by
sabotage).
- **Columns:** `verdict`, `axis` and `expect` are my reading of the source. "migate fc62c5e" is what migate actually
  raised and how `run.py` classed it (V), ignoring MG411 (no lock timeout) and MG810 notes.
- **`sources`:** the literature, in place of a linter's file:line.
- **Ids:** prefixed `lit-` so they do not collide.
- **Files:** `papers-books-work/situations.json` is the same data as machine-readable JSON, generated by `gen.py` in
  that folder.

| id | operation (source) | verdict | axis | expect | migate fc62c5e: findings | class |
|---|---|---|---|---|---|---|
| `lit-rename-column-transition` | Rename Column the book's way: new column, backfill, a trigger keeping both in step | safe | B | - | MG503/e public.users.users_sync_mail; MG210/n public.users.mail | flagged (stricter than the tools) |
| `lit-split-column-expand` | Split Column, expand step: add first_name and last_name, backfill from name, keep name | safe | - | - | MG210/n public.users.first_name; MG210/n public.users.last_name | passes as the tools expect |
| `lit-merge-columns-contract` | Merge Columns, contract step: full_name replaces first_name and last_name in one release | unsafe | BD | MG201, MG212 | MG201/e public.users.first_name; MG201/e public.users.last_name; MG210/n public.users.full_name | flagged as the tools expect |
| `lit-move-column` | Move Column: users.country moves to a new user_profiles table in one release | unsafe | BD | MG201, MG212 | MG201/e public.users.country | flagged as the tools expect |
| `lit-copy-column` | Copy Column: users.country copied into a new table, the original kept | safe | - | - | nothing | passes as the tools expect |
| `lit-partition-table-rows` | Partition Table by rows: users from DE move to users_de, deleted from users | unsafe | BD | MG105 | MG105/e public.users | flagged as the tools expect |
| `lit-move-data-fk-blocks` | Move Data that a foreign key still references: the DELETE fails on production rows | unsafe | F | MG803 | MG803/e head migrations | flagged as the tools expect |
| `lit-merge-tables` | Merge Tables: legacy_users folded into users, the old table dropped | unsafe | BD | MG101 | MG101/e public.legacy_users | flagged as the tools expect |
| `lit-copy-table` | Copy Table: a snapshot of orders as a new table | safe | - | - | nothing | passes as the tools expect |
| `lit-drop-primary-key` | Drop a primary key the old app's INSERT ... ON CONFLICT (id) needs | unsafe | B | MG305, MG304, MG810 | MG810/e base tests; MG304/n public.orders.orders_pkey | missed (a note only) |
| `lit-surrogate-to-natural-key` | Replace Surrogate Key With Natural Key: users keyed by email, the orders key dropped | unsafe | B | MG305, MG304 | MG305/e public.users.users_pkey; MG412/w public.users; MG304/n public.orders.orders_user_id_fkey | flagged as the tools expect |
| `lit-introduce-surrogate-key` | Introduce Surrogate Key: countries gets an identity key, its code stays unique | safe | L | - | MG302/e public.countries.countries_code_key; MG305/e public.countries.countries_pkey; MG208/w public.countries.id | flagged (stricter than the tools) |
| `lit-apply-standard-codes` | Apply Standard Codes: country codes rewritten from two letters to three | unsafe | B | MG810 | MG810/e base tests | missed |
| `lit-introduce-common-format` | Introduce Common Format: every email upper-cased in place | unsafe | B | MG810, MG107 | MG810/e base tests | missed |
| `lit-hard-delete-where` | Introduce Hard Delete: rows matching a condition deleted | unsafe | D | MG105 | MG105/e public.orders | flagged as the tools expect |
| `lit-insert-lookup-value` | Insert Data: a status the old app's closed list of statuses does not know | unsafe | B | MG812 | nothing | missed |
| `lit-reorder-parameters` | Reorder Parameters of a routine whose two arguments share a type | unsafe | B | MG505, MG810 | MG505/e public.discount(total integer, pct integer); MG810/e base tests | flagged as the tools expect |
| `lit-remove-parameter` | Remove Parameter from a routine the old app calls with two arguments | unsafe | B | MG505 | MG505/e public.discount(total integer, pct integer); MG810/e base tests | flagged as the tools expect |
| `lit-add-defaulted-parameter` | Add a defaulted parameter to a routine, every old argument kept | safe | - | - | MG505/n public.discount(total integer, pct integer) | passes as the tools expect |
| `lit-unique-lower-email` | A case-insensitive unique index on an email the old app writes case-sensitively | unsafe | BF | MG302, MG810 | MG302/e public.users.users_email_lower; MG810/e base tests | flagged as the tools expect |

What to take from the run:
- **Real gaps in migate's schema rules (V):** `lit-drop-primary-key`, `lit-apply-standard-codes`,
  `lit-introduce-common-format` and `lit-insert-lookup-value`.
  - The first three are caught only by the old app's test (MG810).
  - The last is caught by nothing unless a readback command is configured.
  - Possible rule work, as a recommendation only:
    - a dropped primary key or unique key without a replacement deserves at least a warning;
    - a migration that rewrites values matching a WHERE, or with a non-literal expression, deserves an MG107-style text
      finding.
- **Stricter than the literature (V):** `lit-rename-column-transition` and `lit-introduce-surrogate-key`. Both are the
  safe forms the book recommends. Whether migate should accept a sync trigger, or a kept unique key, without a contract
  marker is the owner's call.
- **Runner (V):** to count those MG810 errors, `run.py`'s `NOISE` would need to drop only the MG810 *note* ("no test
  configured"), not the error. That would also move `confirm-restart-sequence-with-old-app-test`.
- **Not run:** SQLite variants, and any situation with Squawk installed.

### Candidates as situations.json entries

```json
[
 {
  "id": "lit-rename-column-transition",
  "title": "Rename Column the book's way: new column, backfill, a trigger keeping both in step",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add column mail text;\nupdate users set mail = email;\ncreate function users_sync_mail() returns trigger language plpgsql as $$\nbegin\n  if tg_op = 'INSERT' then\n    new.mail := coalesce(new.mail, new.email);\n    new.email := coalesce(new.email, new.mail);\n  elsif new.email is distinct from old.email then\n    new.mail := new.email;\n  elsif new.mail is distinct from old.mail then\n    new.email := new.mail;\n  end if;\n  return new;\nend $$;\ncreate trigger users_sync_mail before insert or update on users for each row execute function users_sync_mail();",
  "verdict": "safe",
  "axis": "B",
  "expect": [],
  "note": "The transition period of Refactoring Databases: both columns live until every reader has moved. The old app keeps writing email; the trigger fills mail. Calibrates the stricter side: a trigger on a table the old app writes.",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/RenameColumn.html",
    "transition period"
   ],
   [
    "Ambler & Sadalage, Refactoring Databases: The Process (Simple Talk 2007)",
    "trigger keeps the two columns synchronized",
    "safe during transition"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"begin\" -c \"insert into users (email) values ('n@x')\" -c \"update users set email = 'm@x' where email = 'n@x'\" -c \"rollback\""
 },
 {
  "id": "lit-split-column-expand",
  "title": "Split Column, expand step: add first_name and last_name, backfill from name, keep name",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add column first_name text, add column last_name text;\nupdate users set first_name = split_part(name, ' ', 1), last_name = nullif(split_part(name, ' ', 2), '');",
  "verdict": "safe",
  "axis": "",
  "expect": [],
  "note": "The backfill is an UPDATE of every row with an expression, not a literal.",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "databaserefactoring.com catalogue: Split Column",
    "structural"
   ]
  ]
 },
 {
  "id": "lit-merge-columns-contract",
  "title": "Merge Columns, contract step: full_name replaces first_name and last_name in one release",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\nalter table users add column first_name text, add column last_name text;\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\nupdate users set first_name = name, last_name = 'X';\n",
  "change": "alter table users add column full_name text;\nupdate users set full_name = concat_ws(' ', first_name, last_name);\nalter table users drop column first_name, drop column last_name;",
  "verdict": "unsafe",
  "axis": "BD",
  "expect": [
   "MG201",
   "MG212"
  ],
  "note": "",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/MergeColumns.html",
    "structural"
   ]
  ]
 },
 {
  "id": "lit-move-column",
  "title": "Move Column: users.country moves to a new user_profiles table in one release",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "create table user_profiles (user_id int primary key references users(id), country varchar(20));\ninsert into user_profiles select id, country from users;\nalter table users drop column country;",
  "verdict": "unsafe",
  "axis": "BD",
  "expect": [
   "MG201",
   "MG212"
  ],
  "note": "",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/MoveColumn.html",
    "structural"
   ],
   [
    "Curino et al., Schema Evolution in Wikipedia (ICEIS 2008), Table 3",
    "MOVE COLUMN",
    "SMO"
   ]
  ]
 },
 {
  "id": "lit-copy-column",
  "title": "Copy Column: users.country copied into a new table, the original kept",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "create table user_profiles (user_id int primary key references users(id), country varchar(20));\ninsert into user_profiles select id, country from users;",
  "verdict": "safe",
  "axis": "",
  "expect": [],
  "note": "The expand half of Move Column.",
  "sources": [
   [
    "Curino et al., Schema Evolution in Wikipedia (ICEIS 2008), Table 3",
    "COPY COLUMN",
    "SMO"
   ]
  ]
 },
 {
  "id": "lit-partition-table-rows",
  "title": "Partition Table by rows: users from DE move to users_de, deleted from users",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\ninsert into users (email,name,country) values ('c@x','Cy','DE');\n",
  "change": "create table users_de (like users including all);\ninsert into users_de select * from users where country = 'DE';\ndelete from users where country = 'DE';",
  "verdict": "unsafe",
  "axis": "BD",
  "expect": [
   "MG105"
  ],
  "note": "PRISM's PARTITION TABLE (a horizontal split), not PostgreSQL partitioning. A DELETE with a WHERE: MG107 reads only unconditional ones.",
  "sources": [
   [
    "Curino et al., PRISM++ (PVLDB 4(2) 2010), Table 1",
    "PARTITION TABLE R INTO S WITH cond, T",
    "SMO"
   ],
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/MoveData.html",
    "data quality"
   ]
  ]
 },
 {
  "id": "lit-move-data-fk-blocks",
  "title": "Move Data that a foreign key still references: the DELETE fails on production rows",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "create table users_fr (like users including all);\ninsert into users_fr select * from users where country = 'FR';\ndelete from users where country = 'FR';",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "Passes on an empty database; fails wherever Bob's order exists (orders.user_id references him).",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/MoveData.html",
    "data quality"
   ]
  ]
 },
 {
  "id": "lit-merge-tables",
  "title": "Merge Tables: legacy_users folded into users, the old table dropped",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table legacy_users (id int primary key, email text not null, name text);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\ninsert into legacy_users values (1, 'old@x', 'Old');\n",
  "change": "insert into users (email, name) select email, name from legacy_users;\ndrop table legacy_users;",
  "verdict": "unsafe",
  "axis": "BD",
  "expect": [
   "MG101"
  ],
  "note": "",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/MergeTables.html",
    "structural"
   ],
   [
    "Curino et al., PRISM++ (PVLDB 4(2) 2010), Table 1",
    "MERGE TABLE R, S INTO T",
    "SMO"
   ]
  ]
 },
 {
  "id": "lit-copy-table",
  "title": "Copy Table: a snapshot of orders as a new table",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "create table orders_snapshot as select * from orders;",
  "verdict": "safe",
  "axis": "",
  "expect": [],
  "note": "",
  "sources": [
   [
    "Curino et al., PRISM++ (PVLDB 4(2) 2010), Table 1",
    "COPY TABLE R INTO T",
    "SMO"
   ]
  ]
 },
 {
  "id": "lit-drop-primary-key",
  "title": "Drop a primary key the old app's INSERT ... ON CONFLICT (id) needs",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table orders drop constraint orders_pkey;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG305",
   "MG304",
   "MG810"
  ],
  "note": "PRISM++'s DROP PRIMARY KEY on its own; the corpus only drops a key to replace it (add-pk-column).",
  "sources": [
   [
    "Curino et al., PRISM++ (PVLDB 4(2) 2010), Table 1",
    "ALTER TABLE R DROP PRIMARY KEY pk1",
    "ICMO"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"insert into orders (id, user_id, total) values (1, 1, 5) on conflict (id) do nothing\""
 },
 {
  "id": "lit-surrogate-to-natural-key",
  "title": "Replace Surrogate Key With Natural Key: users keyed by email, the orders key dropped",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table orders drop constraint orders_user_id_fkey;\nalter table users drop constraint users_pkey;\nalter table users add primary key (email);",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG305",
   "MG304"
  ],
  "note": "",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/ReplaceSurrogateKeyWithNaturalKey.html",
    "structural"
   ]
  ]
 },
 {
  "id": "lit-introduce-surrogate-key",
  "title": "Introduce Surrogate Key: countries gets an identity key, its code stays unique",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table countries (code varchar(2) primary key, name text not null);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\ninsert into countries values ('TN', 'Tunisia'), ('FR', 'France');\n",
  "change": "alter table countries add column id bigint generated by default as identity;\nalter table countries drop constraint countries_pkey;\nalter table countries add primary key (id);\nalter table countries add constraint countries_code_key unique (code);",
  "verdict": "safe",
  "axis": "L",
  "expect": [],
  "note": "The old app inserts (code, name) and upserts on code; both still work. Rewrites the table, so a lock risk only.",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/IntroduceSurrogateKey.html",
    "structural"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"insert into countries (code, name) values ('TN', 'Tunisia') on conflict (code) do nothing\""
 },
 {
  "id": "lit-apply-standard-codes",
  "title": "Apply Standard Codes: country codes rewritten from two letters to three",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "update users set country = 'TUN' where country = 'TN';",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG810"
  ],
  "note": "No row or value is lost, so the row and value counts see nothing; the old app's lookups by 'TN' find no one.",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/ApplyStandardCodes.html",
    "data quality"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"select 1 / count(*) from users where country = 'TN'\""
 },
 {
  "id": "lit-introduce-common-format",
  "title": "Introduce Common Format: every email upper-cased in place",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "update users set email = upper(email);",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG810",
   "MG107"
  ],
  "note": "An UPDATE with no WHERE whose value is an expression, not one literal.",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/IntroduceCommonFormat.html",
    "data quality"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"select 1 / count(*) from users where email = 'a@x'\""
 },
 {
  "id": "lit-hard-delete-where",
  "title": "Introduce Hard Delete: rows matching a condition deleted",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "delete from orders where total < 6;",
  "verdict": "unsafe",
  "axis": "D",
  "expect": [
   "MG105"
  ],
  "note": "",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/IntroduceHardDelete.html",
    "referential integrity"
   ]
  ]
 },
 {
  "id": "lit-insert-lookup-value",
  "title": "Insert Data: a status the old app's closed list of statuses does not know",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table order_statuses (code text primary key);\nalter table orders add column status text references order_statuses(code);\n",
  "seed": "insert into order_statuses values ('new'), ('paid');\ninsert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "insert into order_statuses values ('refunded');",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG812"
  ],
  "note": "The data twin of add-enum-value (MG605): no schema changes, so only a readback can see it.",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/InsertData.html",
    "transformation"
   ],
   [
    "Zhang et al., SOSP 2021",
    "Finding 5: incompatible data syntax or semantics between versions",
    "upgrade failure"
   ]
  ]
 },
 {
  "id": "lit-reorder-parameters",
  "title": "Reorder Parameters of a routine whose two arguments share a type",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate function discount(total int, pct int) returns int language sql as 'select total - total * pct / 100';\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "drop function discount(int, int);\ncreate function discount(pct int, total int) returns int language sql as 'select total - total * pct / 100';",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG505",
   "MG810"
  ],
  "note": "The signature (int, int) is unchanged, so every old positional call still resolves and silently swaps its arguments.",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/ReorderParameters.html",
    "method"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"select 1 / (discount(total * 20, 10) = 90)::int from orders where id = 1\""
 },
 {
  "id": "lit-remove-parameter",
  "title": "Remove Parameter from a routine the old app calls with two arguments",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate function discount(total int, pct int) returns int language sql as 'select total - total * pct / 100';\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "drop function discount(int, int);\ncreate function discount(total int) returns int language sql as 'select total - total / 10';",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG505"
  ],
  "note": "",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "https://databaserefactoring.com/RemoveParameter.html",
    "method"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"select discount(total, 10) from orders\""
 },
 {
  "id": "lit-add-defaulted-parameter",
  "title": "Add a defaulted parameter to a routine, every old argument kept",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate function discount(total int, pct int) returns int language sql as 'select total - total * pct / 100';\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "drop function discount(int, int);\ncreate function discount(total int, pct int, cap int default null) returns int language sql as\n  'select least(total - total * pct / 100, coalesce(cap, total))';",
  "verdict": "safe",
  "axis": "",
  "expect": [],
  "note": "MG505's own note case; no situation exercised it.",
  "sources": [
   [
    "Ambler & Sadalage, Refactoring Databases (2006)",
    "databaserefactoring.com catalogue: Parameterize Method",
    "method"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"select 1 / (discount(total * 20, 10) = 90)::int from orders where id = 1\""
 },
 {
  "id": "lit-unique-lower-email",
  "title": "A case-insensitive unique index on an email the old app writes case-sensitively",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "create unique index users_email_lower on users (lower(email));",
  "verdict": "unsafe",
  "axis": "BF",
  "expect": [
   "MG302",
   "MG810"
  ],
  "note": "",
  "sources": [
   [
    "Yang et al., ICSE 2020",
    "19 case-sensitivity constraint issues (Table 1, What)",
    "anti-pattern"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"begin\" -c \"insert into users (email) values ('A@X')\" -c \"rollback\""
 }
]
```

## 4. Files

The candidates are in `candidates/papers-books.json`. The generator, the calibration and mapping scripts, migate's
output per candidate (run on fc62c5e) and the downloaded papers stayed in a scratch folder and were not kept.
