# SPDX-License-Identifier: Apache-2.0
require 'yaml'

module ReleaseWorkflowLint
  PIN = /\A[^\s@]+@[0-9a-f]{40}\z/
  PUBLISH = /\A(?:\$\{\{\s*)?inputs\.publish(?:\s*\}\})?\z/

  def self.check(document, name)
    errors = []
    unless document.is_a?(Hash)
      return ["#{name}: expected a workflow mapping"]
    end
    release = File.basename(name).match?(/release/i)
    triggers = document['on'] || document[true]
    if release
      errors << "#{name}: workflow permissions must be empty" unless document['permissions'] == {}
      triggers = { triggers => nil } if triggers.is_a?(String)
      unless triggers.is_a?(Hash) && triggers.keys == ['workflow_dispatch']
        errors << "#{name}: release workflow must only use workflow_dispatch"
      end
    end
    jobs = document['jobs']
    return errors + ["#{name}: missing jobs"] unless jobs.is_a?(Hash)

    jobs.each do |job_name, job|
      unless job.is_a?(Hash)
        errors << "#{name}: invalid job #{job_name}"
        next
      end
      permissions = job['permissions']
      privileged = job.key?('environment') || (permissions.is_a?(Hash) && permissions['id-token'] == 'write')
      if release && privileged && !(job['if'].is_a?(String) && PUBLISH.match?(job['if'].strip))
        errors << "#{name}: #{job_name} needs the exact inputs.publish condition"
      end
      uses = [job['uses']] + Array(job['steps']).filter_map { |step| step['uses'] if step.is_a?(Hash) }
      uses.compact.each do |action|
        next if action.is_a?(String) && (action.start_with?('./') || PIN.match?(action))
        errors << "#{name}: #{job_name} has an unpinned action"
      end
    end
    errors
  end

  def self.load_file(path)
    check(YAML.safe_load_file(path, permitted_classes: [], aliases: false), path)
  rescue Psych::Exception => e
    ["#{path}: invalid YAML: #{e.message}"]
  end
end

if $PROGRAM_NAME == __FILE__
  paths = Dir.glob('.github/workflows/*.{yml,yaml}')
  errors = paths.flat_map { |path| ReleaseWorkflowLint.load_file(path) }
  warn errors.join("\n") unless errors.empty?
  puts "Workflow lint passed for #{paths.length} files." if errors.empty?
  exit(errors.empty? ? 0 : 1)
end
