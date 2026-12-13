#!/usr/bin/env bash
# Install the Rails fixture dependencies on this Windows host.
#
# Puma is the documented Rails server. This host built it with the WinLibs
# MinGW toolchain; a host without a Ruby DevKit should install Puma from its
# RubyInstaller package or use a Linux container instead.
set -euo pipefail

gem install actionpack -v 8.1.4.1 --ignore-dependencies --no-document
gem install actionview -v 8.1.4.1 --ignore-dependencies --no-document
gem install railties -v 8.1.4.1 --ignore-dependencies --no-document
gem install activerecord -v 8.1.4.1 --ignore-dependencies --no-document
# `irb` is already provided by Ruby 4; reinstalling it tries to rebuild io-console.
gem install concurrent-ruby i18n tzinfo minitest rack rack-session rack-test useragent builder erubi rake thor tsort zeitwerk --no-document
gem install nokogiri -v 1.19.7 --ignore-dependencies --no-document
gem install sqlite3 -v 2.10.2 --no-document
gem install rackup -v 2.3.1 --no-document
gem install webrick -v 1.9.2 --no-document
gem install tzinfo-data --no-document
gem list -i nio4r >/dev/null || gem install nio4r --no-document
gem list -i puma -v 8.2.0 >/dev/null || gem install puma -v 8.2.0 --no-document
