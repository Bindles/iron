// Serves the static site from Workers assets. Missing paths are 404s, so a
// broken link is visible instead of silently returning the home page.
export default {
  fetch(request, env) {
    return env.ASSETS.fetch(request);
  },
};
