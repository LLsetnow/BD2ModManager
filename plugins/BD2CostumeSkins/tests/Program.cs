using System;
using System.Linq;
using BD2CostumeSkins;

var count = 0;
void Check(bool ok, string message) { if (!ok) throw new Exception(message); count++; }
void Reject(SkinSettings s) { try { s.Validate(); } catch (ArgumentException) { count++; return; } throw new Exception("Invalid settings accepted"); }
SkinSettings SampleSettings() => new SkinSettings
{
    Mappings = { new SkinMapping { SourceId = "001207", TargetId = "001297" } },
    SelectedSkins = { ["001207"] = "001207" }
};

var defaults = SkinSettings.Defaults();
Check(defaults.Enabled && defaults.Mappings.Count == 16, "Bundled settings should enable all 16 mappings");
Check(defaults.SelectedSkins.Count(pair => pair.Key != pair.Value) == 12, "Bundled settings should select 12 alternate skins");
Check(defaults.Resolve(306, 306) == 396, "Bundled settings should use the current game selection");
Check(defaults.Resolve(1107, 1107) == 1107, "Bundled settings should preserve an original skin selection");
Check(defaults.Resolve(3604, 3604) == 3604 && defaults.Next(3604, 3604) == "003694", "Bundled settings should include 003604 -> 003694");
Check(defaults.Resolve(67502, 67502) == 67502 && defaults.Next(67502, 67502) == "067592", "Bundled settings should include 067502 -> 067592");

var settings = SampleSettings();
settings.Validate();
Check(settings.Resolve(1207, 1207) == 1207, "Selecting the base skin should preserve its design ID");
Check(settings.Next(1207, 1207) == "001297", "First click should choose target");
settings.SelectedSkins["001207"] = "001297";
Check(settings.Resolve(1207, 1207) == 1297, "Selected target must change design ID");
settings.Enabled = false;
Check(!settings.HasSource(1207), "Master switch must disable the local Skin button");
Check(settings.Resolve(1207, 1207) == 1207, "Master switch must restore native appearance");
Check(settings.Resolve(1207, 1298) == 1298, "Master switch must preserve a native server skin");
Check(settings.Mappings[0].Enabled && settings.SelectedSkins["001207"] == "001297", "Master switch cannot discard per-costume settings");
settings.Enabled = true;
Check(settings.Resolve(1207, 1207) == 1297, "Re-enabling must restore the selected skin");
Check(settings.Next(1207, 1297) == "001207", "Second click should restore base");
Check(settings.Resolve(202, 299) == 299, "Unmapped costumes must preserve native appearance");
settings.Mappings[0].Enabled = false;
Check(settings.Resolve(1207, 1207) == 1207, "Disabled mapping should restore native ID");
settings.Validate();
settings.Mappings[0].Enabled = true;
Check(settings.Resolve(1207, 1207) == 1297, "Re-enabling preserves preference");
settings.Mappings.Add(new SkinMapping { SourceId = "001207", TargetId = "001206" });
Check(settings.Next(1207, 1297) == "001206", "Multiple skins should cycle in order");
Check(settings.Next(1207, 1206) == "001207", "Cycle should include base");
settings.Mappings[0].Enabled = false;
Check(settings.Resolve(1207, 1297) == 1207, "Disabled target falls back to base when other skins are enabled");
Check(settings.SelectedSkins["001207"] == "001297", "Resolving cannot mutate saved selection");
settings.Mappings.Add(new SkinMapping { SourceId = "001206", TargetId = "001207" }); Reject(settings);
settings.Mappings.RemoveAt(2);
settings.Mappings.Add(new SkinMapping { SourceId = "001207", TargetId = "001206" }); Reject(settings);
settings.Mappings.RemoveAt(2);
settings.SelectedSkins["001207"] = "001201"; Reject(settings);
settings = SampleSettings(); settings.Mappings[0].SourceId = "1207"; Reject(settings);
Check(!SkinSettings.ValidId("００１２０７") && !SkinSettings.ValidId("000000"), "IDs must use six ASCII digits");
Console.WriteLine($"Skin policy: {count} checks passed");
