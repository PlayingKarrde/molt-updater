import { Fixture, outcome, clone, testFiles } from '../lib/util.mjs';
import { json, recorded } from '../lib/corpus.mjs';

const PLATFORMS = ['win32', 'darwin', 'linux'];

export default function config({ core }) {
  const out = [];
  const cfgs = json('configs.json');

  // ---------------- validateConfig ----------------
  {
    const f = new Fixture('config/validateConfig.json', 'core.validateConfig', 'src/core.js', {
      notes:
        'validateConfig MUTATES its argument (fills install.dir for portable apps) and returns it. For a success, output is the mutated config. ' +
        'For an error, inputAfter shows how far the mutation got before the throw (earlier portable entries are already filled in). ' +
        'error.messageIsEngineSpecific marks messages that embed a V8 error string (invalid regex, raw TypeError).',
    });
    const seen = new Map();
    const add = (name, cfg, sources) => {
      const key = JSON.stringify(cfg === undefined ? { $undefined: true } : cfg);
      if (seen.has(key)) {
        for (const s of sources) seen.get(key).sources.add(s);
        return;
      }
      seen.set(key, { name, cfg, sources: new Set(sources) });
    };
    for (const c of recorded('core.validateConfig')) add(c.sources[0].test, c.args[0], c.sources.map((s) => s.file));
    for (const h of cfgs.validate) add(h.name, h.config, []);
    for (const { name, cfg, sources } of seen.values()) {
      const input = clone(cfg);
      const work = clone(cfg);
      const res = outcome(() => core.validateConfig(work));
      f.add(name, { config: input }, res, { ...(res.error ? { inputAfter: work } : {}), sources: testFiles([...sources].map((file) => ({ file }))) });
    }
    out.push(f);
  }

  // ---------------- validateCategories ----------------
  {
    const f = new Fixture('config/validateCategories.json', 'core.validateCategories', 'src/core.js', {
      notes: 'Pure check, no mutation. output is null on success (the function returns nothing); an error carries the message.',
    });
    const seen = new Set();
    const add = (name, cfg, sources) => {
      const key = JSON.stringify(cfg);
      if (seen.has(key)) return;
      seen.add(key);
      const res = outcome(() => {
        core.validateCategories(clone(cfg));
        return null;
      });
      f.add(name, { config: cfg }, res, { sources: testFiles((sources || []).map((file) => ({ file }))) });
    };
    for (const c of recorded('core.validateCategories')) add(c.sources[0].test, c.args[0], c.sources.map((s) => s.file));
    for (const h of cfgs.validate.filter((v) => v.name.startsWith('categories:'))) {
      if (h.config && typeof h.config === 'object') add(h.name, h.config);
    }
    out.push(f);
  }

  // ---------------- findCategory ----------------
  {
    const f = new Fixture('config/findCategory.json', 'core.findCategory', 'src/core.js', {
      notes: 'output is the matching category object ({name, dir}) or null.',
    });
    for (const h of cfgs.findCategory) f.add(h.name, { config: h.config, category: h.category }, outcome(() => core.findCategory(clone(h.config), h.category)));
    out.push(f);
  }

  // ---------------- portableRootFor / defaultPortableDir ----------------
  {
    const f = new Fixture('config/portableRootFor.json', 'core.portableRootFor', 'src/core.js', {
      notes: 'input: { config, repo }; output: the folder a portable app of that category lives in (string) or null.',
    });
    const g = new Fixture('config/defaultPortableDir.json', 'core.defaultPortableDir', 'src/core.js', {
      notes: 'input: { config, repo }; output: portableRootFor joined with repo.repo (see resolvePortableDir), or null when no root applies.',
    });
    const seen = new Set();
    const add = (name, cfg, repo, sources) => {
      const key = JSON.stringify([cfg, repo]);
      if (seen.has(key)) return;
      seen.add(key);
      const s = testFiles((sources || []).map((file) => ({ file })));
      f.add(name, { config: cfg, repo }, outcome(() => core.portableRootFor(clone(cfg), clone(repo))), { sources: s });
      g.add(name, { config: cfg, repo }, outcome(() => core.defaultPortableDir(clone(cfg), clone(repo))), { sources: s });
    };
    for (const c of recorded('core.portableRootFor')) add(c.sources[0].test, c.args[0], c.args[1], c.sources.map((s) => s.file));
    for (const h of cfgs.portableRoot) add(h.name, h.config, h.repo);
    out.push(f, g);
  }

  // ---------------- resolvePortableDir ----------------
  {
    const f = new Fixture('config/resolvePortableDir.json', 'core.resolvePortableDir', 'src/core.js', {
      notes: 'Not path.join: the separator follows what the user typed (a backslash anywhere in root means "\\\\", else "/"); trailing separators on root are dropped.',
    });
    const seen = new Set();
    const add = (root, repoName, sources) => {
      const key = JSON.stringify([root, repoName]);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(`${JSON.stringify(root)} + ${JSON.stringify(repoName)}`, { root, repoName }, outcome(() => core.resolvePortableDir(root, repoName)), { sources: testFiles((sources || []).map((file) => ({ file }))) });
    };
    for (const c of recorded('core.resolvePortableDir')) add(c.args[0], c.args[1], c.sources.map((s) => s.file));
    for (const h of cfgs.resolvePortableDir) add(h.root, h.repoName);
    out.push(f);
  }

  // ---------------- planRelocations ----------------
  {
    const f = new Fixture('config/planRelocations.json', 'core.planRelocations', 'src/core.js', {
      notes:
        'input: { oldConfig, newConfig, platform }. platform only matters for the case-folding of folders (win32 folds, the others do not). ' +
        'planRelocations MUTATES newConfig (it drops an install.dir that merely repeats the old default); newConfigAfter shows the result when it changed. ' +
        'Every case runs on all three platforms.',
      emptyOutputs: 'name',
    });
    const seen = new Map();
    const add = (name, oldCfg, newCfg, sources) => {
      const key = JSON.stringify([oldCfg, newCfg]);
      if (seen.has(key)) {
        for (const s of sources) seen.get(key).sources.add(s);
        return;
      }
      seen.set(key, { name, oldCfg, newCfg, sources: new Set(sources) });
    };
    for (const c of recorded('core.planRelocations')) add(c.sources[0].test, c.args[0], c.args[1], c.sources.map((s) => s.file));
    for (const h of cfgs.relocations) add(h.name, h.old, h.new, []);
    for (const { name, oldCfg, newCfg, sources } of seen.values()) {
      for (const platform of PLATFORMS) {
        const o = clone(oldCfg);
        const n = clone(newCfg);
        const res = outcome(() => core.planRelocations(o, n, platform));
        const changed = JSON.stringify(n) !== JSON.stringify(newCfg);
        f.add(`${name} [${platform}]`, { oldConfig: oldCfg, newConfig: newCfg, platform }, res, {
          ...(changed ? { newConfigAfter: n } : {}),
          sources: testFiles([...sources].map((file) => ({ file }))),
        });
      }
    }
    out.push(f);
  }

  // ---------------- buildSummary ----------------
  {
    const f = new Fixture('config/buildSummary.json', 'core.buildSummary', 'src/core.js', {
      notes: 'output: { text, counts }. text lines are joined with \\n; the glyphs are U+2713, U+00B7, U+2717, U+2192 and U+2014.',
    });
    const seen = new Set();
    const add = (name, results, sources) => {
      const key = JSON.stringify(results);
      if (seen.has(key)) return;
      seen.add(key);
      f.add(name, { results }, outcome(() => core.buildSummary(clone(results))), { sources: testFiles((sources || []).map((file) => ({ file }))) });
    };
    for (const c of recorded('core.buildSummary')) add(c.sources[0].test, c.args[0], c.sources.map((s) => s.file));
    for (const h of cfgs.summaries) add(h.name, h.results);
    out.push(f);
  }
  return out;
}
