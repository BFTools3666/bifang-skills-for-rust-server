import { buildRoute } from '../../rust-server-package/scripts/cargo-build.mjs';

export { collectArtifacts } from '../../rust-server-package/scripts/cargo-build.mjs';

export function build(context) {
  return buildRoute(context, 'debug');
}
