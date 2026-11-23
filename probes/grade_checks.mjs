// Local grader for the check types the pure Rust core cannot score.
// Reads one JSON object from ANVIL_GRADE_JSON: {answer, checks[]}.
// Prints {"passed":N,"total":M}. No network, no external APIs.
import vm from 'node:vm';

const payload = JSON.parse(process.env.ANVIL_GRADE_JSON || '{}');
const answer = String(payload.answer ?? '');
const checks = Array.isArray(payload.checks) ? payload.checks : [];

function codeOf(text) {
  const blocks = [...text.matchAll(/```(?:js|javascript)?\s*([\s\S]*?)```/gi)].map((m) => m[1]);
  return (blocks.length ? blocks.join('\n') : text).trim();
}

function lastNumber(text) {
  const matches = text.replace(/,/g, '').match(/-?\d+(?:\.\d+)?/g);
  return matches && matches.length ? Number(matches[matches.length - 1]) : null;
}

// ModelDuck's scorer normalizes case and surrounding whitespace before exact
// comparison; matching that keeps anvil's grades comparable with saved baselines.
function normalized(text) {
  return String(text ?? '').trim().toLowerCase();
}

function same(a, b) {
  if (a === b) return true;
  try { return JSON.stringify(a) === JSON.stringify(b); } catch { return false; }
}

function jsTests(check, code) {
  const cases = Array.isArray(check.cases) ? check.cases : [];
  if (!cases.length) return false;
  try {
    const context = vm.createContext({ console: { log() {} } });
    const source = `${code}\n;globalThis.__entry = typeof ${check.entry} === "function" ? ${check.entry} : null;`;
    new vm.Script(source).runInContext(context, { timeout: 1000 });
    const fn = context.__entry;
    if (typeof fn !== 'function') return false;
    return cases.every((c) => {
      const value = fn(...(Array.isArray(c.args) ? c.args : []));
      return same(value, c.expect);
    });
  } catch {
    return false;
  }
}

const DIRECT_KEYS = ['exact', 'contains', 'number', 'choice', 'oneOf', 'regex', 'jsSyntax', 'jsTests'];

function evaluate(check) {
  // Frozen items use {"type":"contains","value":"..."}; generated items use
  // {"contains":"..."}. Support both so one grader serves both exam surfaces.
  const direct = DIRECT_KEYS.find((key) => Object.prototype.hasOwnProperty.call(check, key));
  const kind = direct || check.type;
  const value = direct ? check[direct] : check.value;
  switch (kind) {
    case 'exact':
      return normalized(answer) === normalized(value);
    case 'contains':
      return answer.includes(String(value ?? ''));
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
      // Direct-key form nests the spec: {"jsTests":{entry,cases}}.
      // Typed form keeps it flat: {"type":"jsTests","entry":...,"cases":...}.
      const spec = direct && value && typeof value === 'object' ? value : check;
      return jsTests(spec, codeOf(answer));
    }
    default:
      return false;
  }
}

const passed = checks.filter(evaluate).length;
process.stdout.write(JSON.stringify({ passed, total: checks.length }));
