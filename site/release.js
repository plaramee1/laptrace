// Download section: link the newest release's Windows zip and Linux tarball
// directly. Without JavaScript, or if GitHub's API does not answer, the page
// keeps its plain "Latest release" link. The list endpoint answers [] (not 404)
// while no release exists, so nothing is logged as an error.
(function () {
  var note = document.getElementById('release-note');
  var links = document.getElementById('release-links');
  if (!note || !links || !window.fetch) return;
  fetch('https://api.github.com/repos/plaramee1/laptrace/releases?per_page=10', {
    headers: { Accept: 'application/vnd.github+json' },
  })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (list) {
      if (!Array.isArray(list)) return;
      var rel = list.find(function (r) { return !r.draft && !r.prerelease; }) || list[0];
      if (!rel) {
        note.textContent = 'No release is published yet. Build from source below, or follow Get started.';
        links.querySelector('.btn.primary').remove();
        return;
      }
      var pick = function (re) {
        return (rel.assets || []).find(function (a) { return re.test(a.name); });
      };
      var win = pick(/windows.*\.zip$/i);
      var lin = pick(/linux.*\.tar\.gz$/i);
      note.textContent = 'Latest release: ' + rel.tag_name + '.';
      var add = function (asset, label) {
        if (!asset) return;
        var a = document.createElement('a');
        a.className = 'btn primary';
        a.href = asset.browser_download_url;
        a.textContent = label;
        links.insertBefore(a, links.firstChild);
      };
      add(lin, 'Linux tarball');
      add(win, 'Windows zip');
      if (win || lin) {
        var all = links.querySelector('a[href$="/releases/latest"]');
        if (all) { all.className = 'btn'; all.textContent = 'All files'; }
      }
    })
    .catch(function () { /* offline or rate-limited: keep the plain link */ });
})();
