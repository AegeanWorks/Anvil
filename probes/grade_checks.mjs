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

function evaluate(check) {
  switch (check.type) {
    case 'exact':
      return normalized(answer) === normalized(check.value);
    case 'contains':
      return answer.includes(String(check.value ?? ''));
    case 'number': {
      const n = lastNumber(answer);
      return n !== null && Math.abs(n - Number(check.value)) <= Number(check.tol ?? 0.001);
    }
    case 'choice': {
      const t = answer.trim();
      return t === check.value || t.split(/\s+/).pop() === check.value;
    }
    case 'oneOf':
      return (Array.isArray(check.values) ? check.values : []).some(
        (v) => answer.trim() === v || answer.includes(String(v)),
      );
    case 'regex':
      try { return new RegExp(check.pattern, check.flags || '').test(answer); } catch { return false; }
    case 'jsSyntax':
      try { new vm.Script(codeOf(answer)); return true; } catch { return false; }
    case 'jsTests':
      return jsTests(check, codeOf(answer));
    default:
      return false;
  }
}

const passed = checks.filter(evaluate).length;
process.stdout.write(JSON.stringify({ passed, total: checks.length }));
