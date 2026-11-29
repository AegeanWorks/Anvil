// Local grader for the check types the pure Rust core cannot score.
// Single mode: ANVIL_GRADE_JSON={answer,checks[]} -> {passed,total}.
// Batch mode: --batch, stdin={version:1,items:[{id,answer,checks[]}]}
//              -> {version:1,results:[{id,passed,total,error?}]}.
import vm from 'node:vm';

function codeOf(text) {
  const blocks = [...text.matchAll(/```(?:js|javascript)?\s*([\s\S]*?)```/gi)].map((m) => m[1]);
  return (blocks.length ? blocks.join('\n') : text).trim();
}

function lastNumber(text) {
  const matches = text.replace(/,/g, '').match(/-?\d+(?:\.\d+)?/g);
  return matches && matches.length ? Number(matches[matches.length - 1]) : null;
}

function normalized(text) {
  return String(text ?? '').trim().toLowerCase();
}

function same(a, b) {
  if (a === b) return true;
  try { return JSON.stringify(a) === JSON.stringify(b); } catch { return false; }
}

// Scores one jsTests case inside the answer's VM context under the same
// timeout as the script itself. The source of truth for equality matches
// same(): strict identity first, then a JSON comparison.
function runCase(context, argsJson, expectedJson) {
  const probe = `(() => {
    const value = globalThis.__entry(...${argsJson});
    if (value === ${expectedJson}) return true;
    try { return JSON.stringify(value) === ${expectedJson}; } catch { return false; }
  })()`;
  return new vm.Script(probe).runInContext(context, { timeout: 1000 }) === true;
}

function jsTests(check, code) {
  const cases = Array.isArray(check.cases) ? check.cases : [];
  if (!cases.length) return false;
  try {
    const context = vm.createContext({ console: { log() {} } });
    const source = `${code}\n;globalThis.__entry = typeof ${check.entry} === "function" ? ${check.entry} : null;`;
    new vm.Script(source).runInContext(context, { timeout: 1000 });
    if (typeof context.__entry !== 'function') return false;
    // Each case runs inside its own timeout-bounded script. Calling the
    // extracted function from the host is not covered by runInContext's
    // timeout, so an answer with a loop inside the function body hung the
    // grader forever and one item turned a whole arm into failed probes
    // (wave 22b). A case that cannot finish in 1s fails that case only.
    return cases.every((c) => {
      const args = JSON.stringify(Array.isArray(c.args) ? c.args : []);
      const expected = JSON.stringify(c.expect);
      try { return runCase(context, args, expected); } catch { return false; }
    });
  } catch {
    return false;
  }
}

const DIRECT_KEYS = ['exact', 'contains', 'containsNormalized', 'number', 'choice', 'oneOf', 'regex', 'jsSyntax', 'jsTests'];

function evaluate(check, answer) {
  const direct = DIRECT_KEYS.find((key) => Object.prototype.hasOwnProperty.call(check, key));
  const kind = direct || check.type;
  const value = direct ? check[direct] : check.value;
  switch (kind) {
    case 'exact':
      return normalized(answer) === normalized(value);
    case 'contains':
      return answer.includes(String(value ?? ''));
    case 'containsNormalized': {
      const squash = (text) => String(text ?? '').replace(/\s+/g, '');
      return squash(answer).includes(squash(value));
    }
    case 'number': {
      const n = lastNumber(answer);
      return n !== null && Math.abs(n - Number(value)) <= Number(check.tol ?? 0.001);
    }
    case 'choice': {
      const t = answer.trim();
      return t === value || t.split(/\s+/).pop() === value;
    }
    case 'oneOf': {
      const values = direct ? value : check.values;
      return (Array.isArray(values) ? values : []).some(
        (v) => answer.trim() === v || answer.includes(String(v)),
      );
    }
    case 'regex':
      try { return new RegExp(value, check.flags || '').test(answer); } catch { return false; }
    case 'jsSyntax':
      try { new vm.Script(codeOf(answer)); return true; } catch { return false; }
    case 'jsTests': {
      const spec = direct && value && typeof value === 'object' ? value : check;
      return jsTests(spec, codeOf(answer));
    }
    default:
      return false;
  }
}

function score(answer, checks) {
  const text = String(answer ?? '');
  const list = Array.isArray(checks) ? checks : [];
  const passed = list.filter((check) => {
    try { return evaluate(check, text); } catch { return false; }
  }).length;
  return { passed, total: list.length };
}

function batch(payload) {
  if (payload.version !== 1 || !Array.isArray(payload.items)) throw new Error('batch envelope requires version:1 and items[]');
  const results = payload.items.map((item) => {
    if (!item || typeof item.id !== 'string' || !Array.isArray(item.checks)) throw new Error('batch item requires string id and checks[]');
    return { id: item.id, ...score(item.answer, item.checks) };
  });
  return { version: 1, results };
}

if (process.argv.includes('--persistent')) {
  const readline = await import('node:readline');
  const lines = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
  for await (const line of lines) {
    try { process.stdout.write(JSON.stringify(batch(JSON.parse(line))) + '\n'); }
    catch (error) { process.stderr.write(`Why: invalid grader batch: ${error.message}\n`); process.exitCode = 2; break; }
  }
} else if (process.argv.includes('--batch')) {
  let raw = '';
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', (chunk) => { raw += chunk; });
  process.stdin.on('end', () => {
    try { process.stdout.write(JSON.stringify(batch(JSON.parse(raw)))); }
    catch (error) { process.stderr.write(`Why: invalid grader batch: ${error.message}\n`); process.exitCode = 2; }
  });
} else {
  const payload = JSON.parse(process.env.ANVIL_GRADE_JSON || '{}');
  process.stdout.write(JSON.stringify(score(payload.answer, payload.checks)));
}
