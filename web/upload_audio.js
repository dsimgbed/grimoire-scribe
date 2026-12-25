// fork: Sessions
// Send a recording to the Kindle from the Share page. Mirrors web/upload.js with no accept attribute on the file
// input (on Android an audio accept opens the photo/video picker only; the Kindle checks magic bytes instead).
// Keep each comment on a line of its own so httpd.rs script_bare strips comments cleanly.
(function () {
    'use strict';
    const host = document.getElementById('upload-audio');
    const cfg = window.GRIMOIRE_UPLOAD_AUDIO;
    if (!host || !cfg || !window.XMLHttpRequest) return;
    const w = cfg.words;
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'big';
    button.style.cssText = 'font:inherit;color:inherit;background:none;cursor:pointer';
    button.textContent = w.send;
    const input = document.createElement('input');
    input.type = 'file';
    input.hidden = true;
    const status = document.createElement('p');
    status.className = 'meta';
    status.setAttribute('role', 'status');
    status.setAttribute('aria-live', 'polite');
    const code = document.createElement('p');
    code.style.cssText = 'font-size:2.5em;font-weight:bold;letter-spacing:.1em;margin:.2em 0';
    host.append(button, input, status, code);
    let busy = false;
    button.addEventListener('click', function () {
        if (!busy) input.click();
    });
    function sending(done, total) {
        status.textContent = w.sending.replace('{percent}', Math.min(100, Math.floor(done * 100 / Math.max(1, total))) + '%');
    }
    function coded(x) {
        const m = /^code (\d{4})\n/.exec(x.responseText || '');
        if (!m) return;
        status.textContent = w.confirm;
        code.textContent = w.code.replace('%s', m[1]);
    }
    function finish(c, text) {
        busy = false;
        button.disabled = false;
        code.textContent = '';
        const said = c === 200 ? text.trim().split('\n').pop() : '';
        status.textContent = said === 'attached' ? w.sent :
            said === 'another PDF was sent' || said === 'another upload is being sent' ? w.busy :
            c === 409 ? (text.indexOf('no session') >= 0 ? w.nosess : w.busy) :
            said === 'no room' || c === 507 ? w.full :
            c === 413 ? w.big :
            c === 415 ? w.bad :
            c === 401 || c === 403 ? w.reload :
            c === 503 ? w.wait : w.no;
    }
    input.addEventListener('change', function () {
        const file = input.files && input.files[0];
        input.value = '';
        if (!file || busy) return;
        if (file.size > cfg.max) {
            status.textContent = w.big;
            return;
        }
        const name = file.name.replace(/[\uD800-\uDBFF][\uDC00-\uDFFF]|[\uD800-\uDFFF]/g, function (m) {
            return m.length > 1 ? m : '_';
        });
        busy = true;
        button.disabled = true;
        code.textContent = '';
        sending(0, 1);
        const x = new XMLHttpRequest();
        x.open('POST', '/upload-audio');
        x.setRequestHeader('Content-Type', 'application/octet-stream');
        x.setRequestHeader('X-Grimoire-Token', cfg.token);
        x.setRequestHeader('X-Grimoire-Name', encodeURIComponent(name));
        x.setRequestHeader('X-Grimoire-Phone-Now', String(Date.now()));
        x.setRequestHeader('X-Grimoire-Last-Modified', String(typeof file.lastModified === 'number' ? file.lastModified : 0));
        x.setRequestHeader('X-Grimoire-Phone-Tz', String(new Date().getTimezoneOffset()));
        x.upload.onprogress = function (e) {
            if (e.lengthComputable) sending(e.loaded, e.total);
        };
        x.upload.onload = function () {
            sending(1, 1);
        };
        x.onprogress = x.onreadystatechange = function () {
            coded(x);
        };
        x.onload = function () {
            finish(x.status, x.responseText || '');
        };
        x.onerror = x.onabort = x.ontimeout = function () {
            finish(0, '');
        };
        x.send(file);
    });
})();
