Gem::Specification.new do |s|
  s.name = 'iron_total'
  s.version = '0.1.0'
  s.authors = ['Iron contributors']
  s.summary = 'Checked positive total for Iron'
  s.license = nil
  s.homepage = 'https://github.com/Bindles/iron'
  s.required_ruby_version = '>= 3.4'
  s.platform = Gem::Platform.local
  s.files = ['iron_total.rb', 'iron_total.%EXT%']
  s.require_paths = ['.']
  s.add_runtime_dependency 'fiddle', '>= 1.1', '< 2'
end
