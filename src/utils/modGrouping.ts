import type { BD2Mod } from "../stores/mods";

export type ModDisplayItem<T extends BD2Mod = BD2Mod> =
    | {
        kind: "single";
        key: string;
        mod: T;
    }
    | {
        kind: "group";
        key: string;
        id: string;
        name: string;
        mods: T[];
        allEnabled: boolean;
        someEnabled: boolean;
        enableableMods: T[];
        hasErrors: boolean;
        author?: string;
    };

export function isModEnableable(mod: BD2Mod): boolean {
    return !mod.errors.some((err) => err !== "UnmanagedButInStaging");
}

export function splitModToggleTargets(modOrMods: BD2Mod | readonly BD2Mod[]): {
    toEnable: BD2Mod[];
    toDisable: BD2Mod[];
} {
    const mods = Array.isArray(modOrMods) ? modOrMods : [modOrMods];
    return {
        toEnable: mods.filter((mod) => !mod.enabled && isModEnableable(mod)),
        toDisable: mods.filter((mod) => mod.enabled),
    };
}

export function groupModsForDisplay<T extends BD2Mod>(mods: readonly T[]): ModDisplayItem<T>[] {
    const groups = new Map<string, T[]>();
    for (const mod of mods) {
        if (mod.modGroup) {
            const bucket = groups.get(mod.modGroup.id) ?? [];
            bucket.push(mod);
            groups.set(mod.modGroup.id, bucket);
        }
    }

    const emittedGroups = new Set<string>();
    const result: ModDisplayItem<T>[] = [];

    for (const mod of mods) {
        const groupId = mod.modGroup?.id;
        if (!groupId) {
            result.push({ kind: "single", key: `single:${mod.name}`, mod });
            continue;
        }
        if (emittedGroups.has(groupId)) continue;
        emittedGroups.add(groupId);

        const members = [...(groups.get(groupId) ?? [mod])].sort(
            (a, b) =>
                (a.modGroup?.partIndex ?? 0) - (b.modGroup?.partIndex ?? 0) ||
                a.name.localeCompare(b.name),
        );

        if (members.length < 2) {
            result.push({ kind: "single", key: `single:${members[0].name}`, mod: members[0] });
            continue;
        }

        const authors = [...new Set(members.map((m) => m.author).filter((a): a is string => Boolean(a?.trim())))];
        result.push({
            kind: "group",
            key: `group:${groupId}`,
            id: groupId,
            name: members[0].modGroup?.name || members[0].displayName,
            mods: members,
            allEnabled: members.every((m) => m.enabled),
            someEnabled: members.some((m) => m.enabled),
            enableableMods: members.filter(isModEnableable),
            hasErrors: members.some((m) => !isModEnableable(m)),
            author: authors.length === 1 ? authors[0] : authors.length > 1 ? authors.join(" / ") : undefined,
        });
    }

    return result;
}

export function expandModsWithGroup<T extends BD2Mod>(
    targets: readonly T[],
    allMods: readonly T[],
): T[] {
    const byGroup = new Map<string, T[]>();
    for (const mod of allMods) {
        if (!mod.modGroup) continue;
        const bucket = byGroup.get(mod.modGroup.id) ?? [];
        bucket.push(mod);
        byGroup.set(mod.modGroup.id, bucket);
    }
    for (const members of byGroup.values()) {
        members.sort(
            (a, b) =>
                (a.modGroup?.partIndex ?? 0) - (b.modGroup?.partIndex ?? 0) ||
                a.name.localeCompare(b.name),
        );
    }

    const seen = new Set<string>();
    const expanded: T[] = [];
    for (const target of targets) {
        const members = target.modGroup ? byGroup.get(target.modGroup.id) : undefined;
        if (members && members.length > 1) {
            for (const member of members) {
                if (!seen.has(member.name)) {
                    seen.add(member.name);
                    expanded.push(member);
                }
            }
        } else if (!seen.has(target.name)) {
            seen.add(target.name);
            expanded.push(target);
        }
    }
    return expanded;
}

export function groupDatingChoices<T extends BD2Mod>(mods: readonly T[]): T[][] {
    const items = groupModsForDisplay(mods);
    return items.map((item) => (item.kind === "group" ? item.mods : [item.mod]));
}

export function smartDatingChoices(choices: BD2Mod[][], pending: ReadonlyMap<string, BD2Mod>): BD2Mod[][] {
    const active = choices.filter(choice => choice.some(mod => mod.enabled || pending.has(mod.name)));
    // Never mix sets or replace an existing selection, even if it cannot be completed.
    if (active.length > 1) return [];
    return (active.length ? active : choices).filter(choice =>
        choice.every((mod, index) => isModEnableable(mod) && (!mod.modGroup ||
            (mod.modGroup.partCount === choice.length && mod.modGroup.partIndex === index)))
    );
}
