(function () {
  'use strict';
  const COMMANDS = new Set(['MarkDuplicates', 'SortSam', 'SamToFastq', 'CollectMultipleMetrics']);
  function quote(value) { return "'" + String(value).replace(/'/g, "'\"'\"'") + "'"; }
  class TrialInputError extends Error {
    constructor(message, fieldId, code) {
      super(message); this.name = 'TrialInputError'; this.fieldId = fieldId; this.code = code;
    }
  }
  const PATH_ERRORS = {
    input: {
      field: 'trial-input',
      required: 'Enter an input BAM or CRAM path, such as /data/sample.bam.',
      relative: 'Use a full path starting with / for Input.',
      length: 'The Input path is too long for this builder. Use a shorter path.',
      controls: 'The Input path contains a hidden character or line break. Paste the path on one line.'
    },
    jar: {
      field: 'trial-jar',
      required: 'Enter the upstream Picard JAR path, such as /opt/picard/picard.jar.',
      relative: 'Use a full path starting with / for Upstream Picard JAR.',
      length: 'The Upstream Picard JAR path is too long for this builder. Use a shorter path.',
      controls: 'The Upstream Picard JAR path contains a hidden character or line break. Paste the path on one line.'
    },
    reference: {
      field: 'trial-reference',
      required: 'Reference FASTA is required for CRAM. Enter its full path, such as /refs/GRCh38.fa.',
      relative: 'Use a full path starting with / for Reference FASTA.',
      length: 'The Reference FASTA path is too long for this builder. Use a shorter path.',
      controls: 'The Reference FASTA path contains a hidden character or line break. Paste the path on one line.'
    }
  };
  function path(value, kind, required) {
    value = String(value || '').trim();
    if (!value && !required) return '';
    const messages = PATH_ERRORS[kind];
    const invalid = !value ? 'required' : !value.startsWith('/') ? 'relative' :
      value.length > 4096 ? 'length' : /[\x00-\x1f\x7f]/.test(value) ? 'controls' : null;
    if (invalid) throw new TrialInputError(messages[invalid], messages.field, kind + '.' + invalid);
    return value;
  }
  function buildTrial(values) {
    if (!COMMANDS.has(values.command)) throw new TrialInputError(
      'Choose a command from the list or use the full evaluation guide for another task.', 'trial-command', 'command.unsupported');
    if (!/^\d+\.\d+\.\d+$/.test(values.version)) throw new TrialInputError(
      'The release version on this page is invalid. Reload the page or use the command-line evaluation guide.', null, 'version.invalid');
    const input = path(values.input, 'input', true);
    if (!/\.(bam|cram)$/i.test(input)) throw new TrialInputError(
      'Enter an input path ending in .bam or .cram.', 'trial-input', 'input.extension');
    const jar = path(values.jar, 'jar', true);
    if (!/\.jar$/i.test(jar)) throw new TrialInputError(
      'Enter the upstream Picard file path ending in .jar.', 'trial-jar', 'jar.extension');
    const reference = path(values.reference, 'reference', /\.cram$/i.test(input));
    const lines = [
      '#!/usr/bin/env bash', 'set -euo pipefail',
      'python3 -c \'import sys; assert sys.version_info >= (3, 11), "Python 3.11+ required"\'',
      'for tool in git java; do command -v "$tool" >/dev/null; done',
      'work="$(mktemp -d)"', 'printf \'Trial directory: %s\\n\' "$work"',
      'python3 -m venv "$work/venv"',
      '"$work/venv/bin/python" -m pip install --only-binary=:all: ' + quote('turbo-picard==' + values.version),
      'git clone --depth 1 --branch ' + quote('v' + values.version) + ' \\',
      '  https://github.com/dnncha/turbo-picard.git "$work/source"',
      'turbo_prefix="$("$work/venv/bin/python" -c \'import shlex,sys; from pathlib import Path; print(shlex.quote(str(Path(sys.executable).with_name("turbo-picard"))))\')"',
      '"$work/venv/bin/python" "$work/source/tools/compare_real_data.py" \\',
      '  --skip-build --commands ' + values.command + ' \\',
      '  --input-bam ' + quote(input) + ' \\',
    ];
    if (reference) lines.push('  --reference-fasta ' + quote(reference) + ' \\');

    lines.push('  --picard-command ' + quote('java -jar ' + quote(jar)) + ' \\',
      '  --turbo-picard-command "$turbo_prefix" \\',
      '  --output-dir "$work/results" \\',
      '  --shareable-report "$work/results/shareable.md"',
      'printf \'Evidence retained in %s/results\\n\' "$work"');
    return lines.join('\n');
  }
  function buildFileCheck({pairs, folder, exact = false, reference = ''}) {
    function filename(value, label) {
      const raw = String(value || '');
      if (!raw.trim()) throw new Error('Enter ' + label + '.');
      if (/[\x00-\x1f\x7f\u2028\u2029]/.test(raw)) throw new Error('Remove the line break or hidden character in ' + label + '.');
      if (/^[~-]/.test(raw)) throw new Error('Use an absolute path or a path starting with ./ for ' + label + '.');
      return quote(raw);
    }
    const parts = ['turbo-picard verify --report-dir ' + filename(folder, 'a new report directory')];
    if (!pairs.length) throw new Error('Enter at least one pair of files.');
    if (exact) parts[0] += ' --bytewise';
    else if (pairs.some(pair => pair.some(name => /\.cram$/i.test(name)))) {
      parts.push('--reference ' + filename(reference, 'the CRAM reference FASTA'));
    }
    pairs.forEach(([left, right], index) => {
      const label = ' for pair ' + (index + 1);
      const a = filename(left, 'the candidate path' + label);
      const b = filename(right, 'the original path' + label);
      if (left === right) throw new Error('Choose two different files' + label + '.');
      parts.push('--files ' + a + ' ' + b);
    });
    return parts.join(' \\\n  ');
  }
  if (typeof module !== 'undefined' && module.exports) module.exports = {quote, buildTrial, buildFileCheck};
  if (typeof document === 'undefined') return;

  const COPY = {
    command: {label: 'Copy command', pending: 'Copying command…', copied: 'Command copied. Review it before running.',
      selected: "Command selected. Use your browser's Copy command.", manual: 'Clipboard access is unavailable. Select the command text and copy it using your browser.'},
    commands: {label: 'Copy commands', pending: 'Copying commands…', copied: 'Commands copied. Review them before running.',
      selected: "Commands selected. Use your browser's Copy command.", manual: 'Clipboard access is unavailable. Select the commands and copy them using your browser.'},
    script: {label: 'Copy script', pending: 'Copying script…', copied: 'Script copied. Review it before running.',
      selected: "Script selected. Use your browser's Copy command.", manual: 'Clipboard access is unavailable. Select the script text and copy it using your browser.'},
    example: {label: 'Copy example script', pending: 'Copying example…', copied: 'Example script copied. Replace the example paths before running.',
      selected: "Example script selected. Use your browser's Copy command.", manual: 'Clipboard access is unavailable. Select the example script and copy it using your browser.'}
  };
  const plan = {revision: 0, kind: 'example', state: 'example'};
  const form = document.getElementById('evaluation-builder');
  const scriptSource = document.getElementById('trial-script');
  const scriptCopy = scriptSource ? scriptSource.closest('.codebox').querySelector('[data-copy]') : null;
  function copyKind(button) { return button === scriptCopy ? plan.kind : button.dataset.copyKind || 'command'; }
  function refreshCopy(button) {
    const messages = COPY[copyKind(button)];
    button.textContent = button.dataset.copying ? messages.pending : button.dataset.feedback || messages.label;
    button.setAttribute('aria-label', button.textContent);
    button.disabled = !!button.dataset.invalid || !!button.dataset.copying || (button === scriptCopy && !['example', 'ready'].includes(plan.state));
  }
  function oldCopyMessage() {
    return plan.state === 'ready' ? 'An earlier script was copied. Copy the current script to use the latest values.' :
      'An earlier script was copied. Create a new script for the current settings.';
  }
  document.querySelectorAll('[data-copy]').forEach(button => {
    refreshCopy(button);
    let feedbackTimer;
    button.addEventListener('click', async () => {
      const box = button.closest('.codebox');
      const source = box.querySelector('pre code');
      const status = box.querySelector('.copy-status');
      const messages = COPY[copyKind(button)];
      const revision = plan.revision;
      const text = source.textContent;
      const isScript = button === scriptCopy;
      const changed = () => source.textContent !== text || (isScript && revision !== plan.revision);
      let timeout;
      clearTimeout(feedbackTimer);
      delete button.dataset.feedback;
      button.dataset.copying = 'true'; button.setAttribute('aria-busy', 'true'); refreshCopy(button);
      status.textContent = messages.pending;
      try {
        if (!navigator.clipboard || !window.isSecureContext) throw new Error('Clipboard unavailable');
        await Promise.race([
          navigator.clipboard.writeText(text),
          new Promise((_, reject) => {timeout = setTimeout(() => reject(new Error('Clipboard timeout')), 8000);})
        ]);
        status.textContent = changed() ? (isScript ? oldCopyMessage() : 'An earlier command was copied. Copy the current version before running.') : messages.copied;
        if (!changed()) button.dataset.feedback = 'Copied';
      } catch (_) {
        if (changed()) {
          status.textContent = !isScript ? 'Settings changed while copying. Copy the updated command.' : plan.state === 'ready' ? 'Settings changed during copying. Copy the current script.' :
            'Settings changed during copying. Create a new script before copying.';
        } else {
          let selected = false;
          try {
            const selection = window.getSelection();
            if (selection) {
              const range = document.createRange(); range.selectNodeContents(source);
              selection.removeAllRanges(); selection.addRange(range); selected = true;
            }
          } catch (_) {  }
          status.textContent = selected ? messages.selected : messages.manual;
          if (selected) button.dataset.feedback = 'Selected';
          if (!selected) source.closest('pre').focus();
        }
      } finally {
        clearTimeout(timeout); delete button.dataset.copying; button.removeAttribute('aria-busy'); refreshCopy(button);
        if (button.dataset.feedback) {
          feedbackTimer = setTimeout(() => { delete button.dataset.feedback; refreshCopy(button); }, 1800);
        }
      }
    });
  });
  const files = document.getElementById('file-check');
  if (files) {
    const pairs = document.getElementById('file-pairs');
    const folder = document.getElementById('output-review');
    const reference = document.getElementById('files-reference');
    const exact = document.getElementById('exact-check');
    const box = document.getElementById('file-command');
    const button = box.querySelector('[data-copy]');
    const error = document.getElementById('file-error');
    const code = box.querySelector('code');
    const policy = document.getElementById('check-policy');
    const update = () => {
      const data = Array.from(pairs.querySelectorAll('fieldset'), (row, index) => {
        row.querySelector('legend').textContent = 'File pair ' + (index + 1);
        const remove = row.querySelector('button');
        remove.hidden = pairs.childElementCount === 1;
        remove.setAttribute('aria-label', 'Remove pair ' + (index + 1));
        return Array.from(row.querySelectorAll('input'), field => field.value);
      });
      const cram = data.some(pair => pair.some(value => /\.cram$/i.test(value)));
      document.getElementById('reference-field').hidden = !cram || exact.checked;
      policy.textContent = exact.checked ?
        'Every byte must match, including compression and metadata.' :
        'Use the rules for each file type. For example, BAM records are compared in order, and comments in Picard metrics are ignored.';
      box.querySelector('.copy-status').textContent = '';
      try {
        code.textContent = buildFileCheck({pairs: data, folder: folder.value, exact: exact.checked, reference: reference.value});
        error.textContent = '';
        box.hidden = false;
        delete button.dataset.invalid;
      } catch (issue) {
        code.textContent = '';
        box.hidden = true;
        button.dataset.invalid = 'true';
        error.textContent = issue.message;
      }
      refreshCopy(button);
    };
    const addPair = (left = '', right = '') => {
      const row = document.createElement('fieldset');
      row.append(document.createElement('legend'));
      const fields = ['Candidate output', 'Original output'].map((prompt, index) => {
        const label = document.createElement('label');
        label.textContent = prompt;
        const field = document.createElement('input');
        field.autocomplete = 'off';
        field.spellcheck = false;
        field.autocapitalize = 'off';
        field.value = index ? right : left;
        field.placeholder = index ? 'original.metrics.txt' : 'new.metrics.txt';
        label.append(field);
        row.append(label);
        return field;
      });
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.textContent = 'Remove';
      remove.addEventListener('click', () => {
        const next = row.nextElementSibling || row.previousElementSibling;
        row.remove();
        update();
        next.querySelector('input').focus();
      });
      row.append(remove);
      pairs.append(row);
      update();
      if (!left) fields[0].focus();
    };
    files.addEventListener('input', update);
    document.getElementById('add-pair').addEventListener('click', () => addPair());
    addPair('new.bam', 'original.bam');
    files.hidden = false;
  }
  const specimen = document.querySelector('[data-specimen]');
  if (specimen) {
    const group = specimen.querySelector('.switcher');
    const buttons = Array.from(group.querySelectorAll('button'));
    const note = specimen.querySelector('.specimen-detail');
    const matchMessage = note.textContent;
    group.hidden = false;
    for (const button of buttons) {
      button.addEventListener('click', () => {
        const mismatch = button.dataset.verdict === 'diff';
        buttons.forEach(other => other.setAttribute('aria-pressed', String(button === other)));
        specimen.classList.toggle('diff', mismatch);
        specimen.querySelector('.verdict-icon').textContent = mismatch ? '!' : '✓';
        document.getElementById('specimen-outcome').textContent = mismatch ? 'Flag differs at record 2' : 'All three flags match';
        document.getElementById('demo-flag').textContent = mismatch ? '0' : '1024';
        note.textContent = mismatch ?
          'Illustration with one flag changed. The second read lost its duplicate flag. Verification would exit 1 and point to record 2 in private.json.' :
          matchMessage;
      });
    }
  }
  const lookup = document.getElementById('command-lookup');
  if (lookup) {
    const messages = {
      'partial-native': 'Runs in Rust for supported options. Check the limits before switching.',
      'native': 'Runs in Rust. Review the documented options and output checks.',
      'fallback-only': 'Requires upstream Picard and Java. This command has no native speedup.',
      'utility': 'A Turbo Picard utility. This is separate from the Picard command set.'
    };
    const link = document.getElementById('lookup-jump');
    const verdict = document.getElementById('lookup-verdict');
    const update = () => {
      const selected = lookup.selectedOptions[0];
      const kind = selected.dataset.kind;
      link.hash = selected.value;
      link.setAttribute('aria-label', 'View scope for ' + selected.value);
      verdict.textContent = messages[kind];
      verdict.dataset.kind = kind;
    };
    lookup.closest('.lookup-control').hidden = false;
    lookup.addEventListener('change', update);
    update();
  }
  const search = document.getElementById('command-search');
  if (search) {
    const filter = document.getElementById('command-filter');
    const rows = Array.from(document.querySelectorAll('[data-command]'));
    const number = new Intl.NumberFormat(document.documentElement.lang || 'en');
    const names = new Map(rows.map(row => [row.dataset.command.toLowerCase(), row]));
    const indexed = rows.map(row => ({row, text: row.textContent.toLowerCase()}));
    const apply = () => {
      const q = search.value.trim().toLowerCase();
      const exact = names.get(q);
      let count = 0;
      for (const {row, text} of indexed) {
        const kind = row.dataset.kind;
        const showKind = filter.value === 'all' || (filter.value === 'accelerated' ?
          row.dataset.status !== 'fallback-only' : filter.value === 'workload' ?
          ['native', 'partial-native'].includes(kind) : kind === filter.value);
        const matches = showKind && (exact ? exact === row : text.includes(q));
        row.hidden = !matches;
        if (matches) count++;
      }
      document.getElementById('catalogue-count').textContent =
        number.format(count) + ' of ' + number.format(rows.length) + ' entries shown.' +
        (exact && count ? ' Exact command match.' : '');
      document.getElementById('no-commands').hidden = count !== 0;
    };
    const focusHash = () => {
      const row = names.get(window.location.hash.slice(1).toLowerCase());
      if (!row) return false;
      filter.value = 'all';
      search.value = row.dataset.command;
      row.querySelector('details').open = true;
      apply();
      return true;
    };
    const reset = () => {
      filter.value = 'all';
      search.value = '';
      if (window.location.hash && window.history.replaceState) {
        window.history.replaceState(null, '', window.location.pathname);
      }
      apply();
      search.focus();
    };
    const clear = document.getElementById('clear-filters');
    clear.hidden = false;
    clear.addEventListener('click', reset);
    search.addEventListener('input', apply);
    filter.addEventListener('change', apply);
    window.addEventListener('hashchange', focusHash);
    if (!focusHash()) apply();
  }
  if (form) {
    const button = document.getElementById('generate-trial'); button.disabled = false;
    const fields = Array.from(form.querySelectorAll('input,select'));
    function clearErrors() {
      document.getElementById('trial-error').textContent = '';
      fields.forEach(field => {
        field.removeAttribute('aria-invalid');
        const errorId = field.id + '-error';
        const described = (field.getAttribute('aria-describedby') || '').split(/\s+/).filter(id => id && id !== errorId);
        if (described.length) field.setAttribute('aria-describedby', described.join(' '));
        else field.removeAttribute('aria-describedby');
        const error = document.getElementById(errorId);
        if (error) {error.textContent = ''; error.hidden = true;}
      });
    }
    function setState(state, message) {
      plan.state = state; form.dataset.scriptState = state;
      document.getElementById('trial-script-label').textContent = plan.kind === 'example' ? 'Example script' :
        state === 'ready' ? 'Comparison script' : 'Previous script';
      document.getElementById('trial-plan-status').textContent = message;
      refreshCopy(scriptCopy);
    }
    function updateReference() {
      document.getElementById('trial-reference').required = /\.cram$/i.test(document.getElementById('trial-input').value.trim());
    }
    const stale = () => {
      plan.revision++; clearErrors(); updateReference();
      scriptSource.closest('.codebox').querySelector('.copy-status').textContent = '';
      setState('stale', 'The script below uses earlier values. Create a new script before copying.');
    };

    form.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing && event.target.tagName === 'INPUT') {event.preventDefault(); button.click();}
    });
    fields.forEach(field => {field.addEventListener('input', stale); field.addEventListener('change', stale);});
    updateReference(); form.dataset.scriptState = 'example';
    button.addEventListener('click', () => {
      plan.revision++; clearErrors();
      scriptSource.closest('.codebox').querySelector('.copy-status').textContent = '';
      try {
        const script = buildTrial({version: document.body.dataset.version,
          command: document.getElementById('trial-command').value,
          input: document.getElementById('trial-input').value,
          jar: document.getElementById('trial-jar').value,
          reference: document.getElementById('trial-reference').value});
        scriptSource.textContent = script; plan.kind = 'script';
        setState('ready', 'Created in this browser. Review paths, task options and temporary storage before running it. This builder has not opened your files.');
      } catch (e) {
        const message = e instanceof TrialInputError ? e.message :
          'The script could not be created. Try again or use the command-line evaluation guide.';
        const field = e instanceof TrialInputError && e.fieldId ? document.getElementById(e.fieldId) : null;
        if (field) {
          const errorId = field.id + '-error';
          const error = document.getElementById(errorId); error.textContent = message; error.hidden = false;
          field.setAttribute('aria-invalid', 'true');
          field.setAttribute('aria-describedby', ((field.getAttribute('aria-describedby') || '') + ' ' + errorId).trim());
        } else document.getElementById('trial-error').textContent = message;
        setState('invalid', 'Script not updated. Fix the error above, then create a new script.');
        if (field) field.focus();
      }
    });
  }
}());
